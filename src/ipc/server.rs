use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::{env, io, process};

use anyhow::Context;
use async_channel::{Receiver, Sender, TrySendError};
use calloop::futures::Scheduler;
use calloop::io::Async;
use directories::BaseDirs;
use futures_util::io::{AsyncReadExt, BufReader};
use futures_util::{select_biased, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, FutureExt as _};
use niri_config::OutputName;
use niri_ipc::state::{EventStreamState, EventStreamStatePart as _};
use niri_ipc::{
    Action, Event, KeyboardLayouts, OutputConfigChanged, Overview, Reply, Request, Response,
    Timestamp, WindowActionResult, WindowActionStatus, WindowLayout, Workspace,
};
use smithay::backend::input::InputTime;
use smithay::desktop::layer_map_for_output;
use smithay::input::pointer::{
    CursorIcon, CursorImageStatus, Focus, GrabStartData as PointerGrabStartData,
};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction};
use smithay::reexports::rustix::fs::unlink;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::shell::wlr_layer::{KeyboardInteractivity, Layer};

use crate::backend::IpcOutputMap;
use crate::handlers::image_copy_capture::{source_mapped_id, source_output};
use crate::input::pick_window_grab::PickWindowGrab;
use crate::layout::workspace::WorkspaceId;
use crate::niri::State;
use crate::utils::{version, with_toplevel_role};
use crate::window::Mapped;

// If an event stream client fails to read events fast enough that we accumulate more than this
// number in our buffer, we drop that event stream client.
const EVENT_STREAM_BUFFER_SIZE: usize = 64;

pub struct IpcServer {
    /// Path to the IPC socket.
    ///
    /// This is `None` when creating `IpcServer` without a socket.
    pub socket_path: Option<PathBuf>,
    event_streams: Rc<RefCell<Vec<EventStreamSender>>>,
    event_stream_state: Rc<RefCell<EventStreamState>>,
    /// What the last refresh reported of an interactive move. Not part of the replicated state.
    move_snapshot: RefCell<Option<MoveSnapshot>>,
}

/// What the event stream last said about an interactive move.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveSnapshot {
    pub window: u64,
    pub output: String,
    pub in_zone: bool,
}

/// Events for one refresh. `minimized` says how a move that just ended, ended.
pub fn move_events(
    prev: Option<&MoveSnapshot>,
    now: Option<&MoveSnapshot>,
    minimized: bool,
) -> Vec<Event> {
    let started = |s: &MoveSnapshot| Event::InteractiveMoveStarted {
        window: s.window,
        output: s.output.clone(),
        in_zone: s.in_zone,
    };
    let ended = |s: &MoveSnapshot, minimized| Event::InteractiveMoveEnded {
        window: s.window,
        minimized,
    };

    match (prev, now) {
        (None, None) => vec![],
        (None, Some(now)) => vec![started(now)],
        (Some(prev), None) => vec![ended(prev, minimized)],
        (Some(prev), Some(now)) if prev.window != now.window => {
            vec![ended(prev, minimized), started(now)]
        }
        (Some(prev), Some(now)) if prev == now => vec![],
        (Some(_), Some(now)) => vec![Event::InteractiveMoveChanged {
            window: now.window,
            output: now.output.clone(),
            in_zone: now.in_zone,
        }],
    }
}

struct ClientCtx {
    event_loop: LoopHandle<'static, State>,
    scheduler: Scheduler<()>,
    ipc_outputs: Arc<Mutex<IpcOutputMap>>,
    event_streams: Rc<RefCell<Vec<EventStreamSender>>>,
    event_stream_state: Rc<RefCell<EventStreamState>>,
}

struct EventStreamClient {
    events: Receiver<Event>,
    disconnect: Receiver<()>,
    write: Box<dyn AsyncWrite + Unpin>,
}

struct EventStreamSender {
    events: Sender<Event>,
    disconnect: Sender<()>,
}

impl IpcServer {
    pub fn start(
        event_loop: &LoopHandle<'static, State>,
        wayland_socket_name: Option<&OsStr>,
    ) -> anyhow::Result<Self> {
        let _span = tracy_client::span!("Ipc::start");

        let socket_path = if let Some(wayland_socket_name) = wayland_socket_name {
            let wayland_socket_name = wayland_socket_name.to_string_lossy();
            let socket_name = format!("niri.{wayland_socket_name}.{}.sock", process::id());
            let mut socket_path = socket_dir();
            socket_path.push(socket_name);

            let listener = UnixListener::bind(&socket_path).context("error binding socket")?;
            listener
                .set_nonblocking(true)
                .context("error setting socket to non-blocking")?;

            let source = Generic::new(listener, Interest::READ, Mode::Level);
            event_loop
                .insert_source(source, |_, socket, state| {
                    match socket.accept() {
                        Ok((stream, _)) => on_new_ipc_client(state, stream),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                        Err(e) => return Err(e),
                    }

                    Ok(PostAction::Continue)
                })
                .unwrap();

            Some(socket_path)
        } else {
            None
        };

        Ok(Self {
            socket_path,
            event_streams: Rc::new(RefCell::new(Vec::new())),
            event_stream_state: Rc::new(RefCell::new(EventStreamState::default())),
            move_snapshot: RefCell::new(None),
        })
    }

    fn send_event(&self, event: Event) {
        let mut streams = self.event_streams.borrow_mut();
        let mut to_remove = Vec::new();
        for (idx, stream) in streams.iter_mut().enumerate() {
            match stream.events.try_send(event.clone()) {
                Ok(()) => (),
                Err(TrySendError::Closed(_)) => to_remove.push(idx),
                Err(TrySendError::Full(_)) => {
                    warn!(
                        "disconnecting IPC event stream client \
                         because it is reading events too slowly"
                    );
                    to_remove.push(idx);
                }
            }
        }

        for idx in to_remove.into_iter().rev() {
            let stream = streams.swap_remove(idx);
            let _ = stream.disconnect.send_blocking(());
        }
    }
}

#[cfg(test)]
impl IpcServer {
    /// The window record an IPC client would currently see.
    pub fn window_record(&self, id: u64) -> Option<niri_ipc::Window> {
        let state = self.event_stream_state.borrow();
        state.windows.windows.get(&id).cloned()
    }

    /// Registers an event stream client and returns what it would receive.
    pub fn subscribe_for_test(&self) -> Receiver<Event> {
        let (events_tx, events_rx) = async_channel::bounded(EVENT_STREAM_BUFFER_SIZE);
        let (disconnect_tx, _disconnect_rx) = async_channel::bounded(1);
        self.event_streams.borrow_mut().push(EventStreamSender {
            events: events_tx,
            disconnect: disconnect_tx,
        });
        events_rx
    }

    /// What the last refresh reported of an interactive move.
    pub fn move_snapshot(&self) -> Option<MoveSnapshot> {
        self.move_snapshot.borrow().clone()
    }

    /// Whether an IPC client would currently see a window covering the strip of `output`.
    #[cfg(test)]
    pub fn shelf_record(&self, output: &str) -> Option<bool> {
        let state = self.event_stream_state.borrow();
        state.minimize_shelf.covered.get(output).copied()
    }

    /// The initial burst a new event stream client would receive.
    #[cfg(test)]
    pub fn replicated_for_test(&self) -> Vec<Event> {
        self.event_stream_state.borrow().replicate()
    }

    /// The minimized-window record an IPC client would currently see.
    pub fn minimized_record(&self, id: u64) -> Option<niri_ipc::MinimizedWindow> {
        let state = self.event_stream_state.borrow();
        state
            .minimized_windows
            .windows
            .iter()
            .find(|window| window.id == id)
            .cloned()
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        if let Some(socket_path) = &self.socket_path {
            let _ = unlink(socket_path);
        }
    }
}

fn socket_dir() -> PathBuf {
    BaseDirs::new()
        .as_ref()
        .and_then(|x| x.runtime_dir())
        .map(|x| x.to_owned())
        .unwrap_or_else(env::temp_dir)
}

fn on_new_ipc_client(state: &mut State, stream: UnixStream) {
    let _span = tracy_client::span!("on_new_ipc_client");
    trace!("new IPC client connected");

    let stream = match state.niri.event_loop.adapt_io(stream) {
        Ok(stream) => stream,
        Err(err) => {
            warn!("error making IPC stream async: {err:?}");
            return;
        }
    };

    let ipc_server = state.niri.ipc_server.as_ref().unwrap();

    let ctx = ClientCtx {
        event_loop: state.niri.event_loop.clone(),
        scheduler: state.niri.scheduler.clone(),
        ipc_outputs: state.backend.ipc_outputs(),
        event_streams: ipc_server.event_streams.clone(),
        event_stream_state: ipc_server.event_stream_state.clone(),
    };

    let future = async move {
        if let Err(err) = handle_client(ctx, stream).await {
            warn!("error handling IPC client: {err:?}");
        }
    };
    if let Err(err) = state.niri.scheduler.schedule(future) {
        warn!("error scheduling IPC stream future: {err:?}");
    }
}

async fn handle_client(ctx: ClientCtx, stream: Async<'static, UnixStream>) -> anyhow::Result<()> {
    let (read, mut write) = stream.split();
    let mut read = BufReader::new(read);

    loop {
        // Don't keep buf around to avoid clients wasting RAM by filling it with bogus data.
        let mut buf = Vec::new();
        let res = read.read_until(b'\n', &mut buf).await;
        match res {
            Ok(0) => return Ok(()),
            Ok(_) => (),
            // Normal client disconnection.
            Err(err) if err.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            Err(err) => {
                return Err(err).context("error reading request");
            }
        }

        let request = serde_json::from_slice(&buf)
            .context("error parsing request")
            .map_err(|err| err.to_string());
        let requested_error = matches!(request, Ok(Request::ReturnError));
        let requested_event_stream = matches!(request, Ok(Request::EventStream));

        let reply = match request {
            Ok(request) => process(&ctx, request).await,
            Err(err) => Err(err),
        };

        if let Err(err) = &reply {
            if !requested_error {
                warn!("error processing IPC request: {err:?}");
            }
        }

        buf.clear();
        serde_json::to_writer(&mut buf, &reply).context("error formatting reply")?;
        buf.push(b'\n');
        write.write_all(&buf).await.context("error writing reply")?;

        if requested_event_stream {
            let (events_tx, events_rx) = async_channel::bounded(EVENT_STREAM_BUFFER_SIZE);
            let (disconnect_tx, disconnect_rx) = async_channel::bounded(1);

            // Spawn a task for the client.
            let client = EventStreamClient {
                events: events_rx,
                disconnect: disconnect_rx,
                write: Box::new(write) as _,
            };
            let future = async move {
                if let Err(err) = handle_event_stream_client(client).await {
                    warn!("error handling IPC event stream client: {err:?}");
                }
            };
            if let Err(err) = ctx.scheduler.schedule(future) {
                warn!("error scheduling IPC event stream future: {err:?}");
            }

            // Send the initial state.
            {
                let state = ctx.event_stream_state.borrow();
                for event in state.replicate() {
                    events_tx
                        .try_send(event)
                        .expect("initial event burst had more events than buffer size");
                }
            }

            // Add it to the list.
            {
                let mut streams = ctx.event_streams.borrow_mut();
                let sender = EventStreamSender {
                    events: events_tx,
                    disconnect: disconnect_tx,
                };
                streams.push(sender);
            }

            return Ok(());
        }
    }
}

async fn process(ctx: &ClientCtx, request: Request) -> Reply {
    let response = match request {
        Request::ReturnError => return Err(String::from("example compositor error")),
        Request::Version => Response::Version(version()),
        Request::Outputs => {
            let ipc_outputs = ctx.ipc_outputs.lock().unwrap().clone();
            let outputs = ipc_outputs.values().cloned().map(|o| (o.name.clone(), o));
            Response::Outputs(outputs.collect())
        }
        Request::Workspaces => {
            let state = ctx.event_stream_state.borrow();
            let workspaces = state.workspaces.workspaces.values().cloned().collect();
            Response::Workspaces(workspaces)
        }
        Request::Windows => {
            let state = ctx.event_stream_state.borrow();
            let windows = state.windows.windows.values().cloned().collect();
            Response::Windows(windows)
        }
        Request::MinimizedWindows => {
            let state = ctx.event_stream_state.borrow();
            Response::MinimizedWindows(state.minimized_windows.windows.clone())
        }
        Request::Layers => {
            let (tx, rx) = async_channel::bounded(1);
            ctx.event_loop.insert_idle(move |state| {
                let mut layers = Vec::new();
                for output in state.niri.global_space.outputs() {
                    let name = output.name();
                    for surface in layer_map_for_output(output).layers() {
                        let layer = match surface.layer() {
                            Layer::Background => niri_ipc::Layer::Background,
                            Layer::Bottom => niri_ipc::Layer::Bottom,
                            Layer::Top => niri_ipc::Layer::Top,
                            Layer::Overlay => niri_ipc::Layer::Overlay,
                        };
                        let keyboard_interactivity =
                            match surface.cached_state().keyboard_interactivity {
                                KeyboardInteractivity::None => {
                                    niri_ipc::LayerSurfaceKeyboardInteractivity::None
                                }
                                KeyboardInteractivity::Exclusive => {
                                    niri_ipc::LayerSurfaceKeyboardInteractivity::Exclusive
                                }
                                KeyboardInteractivity::OnDemand => {
                                    niri_ipc::LayerSurfaceKeyboardInteractivity::OnDemand
                                }
                            };

                        layers.push(niri_ipc::LayerSurface {
                            namespace: surface.namespace().to_owned(),
                            output: name.clone(),
                            layer,
                            keyboard_interactivity,
                        });
                    }
                }

                let _ = tx.send_blocking(layers);
            });
            let result = rx.recv().await;
            let layers = result.map_err(|_| String::from("error getting layers info"))?;
            Response::Layers(layers)
        }
        Request::KeyboardLayouts => {
            let state = ctx.event_stream_state.borrow();
            let layout = state.keyboard_layouts.keyboard_layouts.clone();
            let layout = layout.expect("keyboard layouts should be set at startup");
            Response::KeyboardLayouts(layout)
        }
        Request::FocusedWindow => {
            let state = ctx.event_stream_state.borrow();
            let windows = &state.windows.windows;
            let window = windows.values().find(|win| win.is_focused).cloned();
            Response::FocusedWindow(window)
        }
        Request::PickWindow => {
            let (tx, rx) = async_channel::bounded(1);
            ctx.event_loop.insert_idle(move |state| {
                let pointer = state.niri.seat.get_pointer().unwrap();
                let start_data = PointerGrabStartData {
                    focus: None,
                    button: 0,
                    location: pointer.current_location(),
                };
                let grab = PickWindowGrab::new(start_data);
                // The `WindowPickGrab` ungrab handler will cancel the previous ongoing pick, if
                // any.
                pointer.set_grab(state, grab, SERIAL_COUNTER.next_serial(), Focus::Clear);
                state.niri.pick_window = Some(tx);
                state
                    .niri
                    .cursor_manager
                    .set_cursor_image(CursorImageStatus::Named(CursorIcon::Crosshair));
                // Redraw to update the cursor.
                state.niri.queue_redraw_all();
            });
            let result = rx.recv().await;
            let id = result.map_err(|_| String::from("error getting picked window info"))?;
            let window = id.and_then(|id| {
                let state = ctx.event_stream_state.borrow();
                state.windows.windows.get(&id.get()).cloned()
            });
            Response::PickedWindow(window)
        }
        Request::PickColor => {
            let (tx, rx) = async_channel::bounded(1);
            ctx.event_loop.insert_idle(move |state| {
                state.handle_pick_color(tx);
            });
            let result = rx.recv().await;
            let color = result.map_err(|_| String::from("error getting picked color"))?;
            Response::PickedColor(color)
        }
        Request::Action(action) => {
            validate_action(&action)?;

            let (tx, rx) = async_channel::bounded(1);

            ctx.event_loop.insert_idle(move |state| {
                let result = state.run_ipc_action(action);
                let _ = tx.send_blocking(result);
            });

            // Wait until the action has been processed before returning. This is important for a
            // few actions, for instance for DoScreenTransition this wait ensures that the screen
            // contents were sampled into the texture.
            match rx.recv().await {
                Ok(Some(result)) => Response::WindowActionResult(result),
                Ok(None) | Err(_) => Response::Handled,
            }
        }
        Request::Output { output, action } => {
            action.validate()?;

            let ipc_outputs = ctx.ipc_outputs.lock().unwrap();
            let found = ipc_outputs
                .values()
                .any(|o| OutputName::from_ipc_output(o).matches(&output));
            let response = if found {
                OutputConfigChanged::Applied
            } else {
                OutputConfigChanged::OutputWasMissing
            };
            drop(ipc_outputs);

            ctx.event_loop.insert_idle(move |state| {
                state.apply_transient_output_config(&output, action);
            });

            Response::OutputConfigChanged(response)
        }
        Request::FocusedOutput => {
            let (tx, rx) = async_channel::bounded(1);
            ctx.event_loop.insert_idle(move |state| {
                let active_output = state
                    .niri
                    .layout
                    .active_output()
                    .map(|output| output.name());

                let output = active_output.and_then(|active_output| {
                    state
                        .backend
                        .ipc_outputs()
                        .lock()
                        .unwrap()
                        .values()
                        .find(|o| o.name == active_output)
                        .cloned()
                });

                let _ = tx.send_blocking(output);
            });
            let result = rx.recv().await;
            let output = result.map_err(|_| String::from("error getting active output info"))?;
            Response::FocusedOutput(output)
        }
        Request::EventStream => Response::Handled,
        Request::OverviewState => {
            let state = ctx.event_stream_state.borrow();
            let is_open = state.overview.is_open;
            Response::OverviewState(Overview { is_open })
        }
        Request::Casts => {
            let state = ctx.event_stream_state.borrow();
            let casts = state.casts.casts.values().cloned().collect();
            Response::Casts(casts)
        }
    };

    Ok(response)
}

impl State {
    /// Runs an action received over IPC and resolves its semantic window result, if it has one.
    pub fn run_ipc_action(&mut self, ipc_action: Action) -> Option<WindowActionResult> {
        let action = niri_config::Action::from(ipc_action.clone());
        // Make sure some logic like workspace clean-up has a chance to run before doing
        // actions.
        self.niri.advance_animations();
        let probe = WindowActionProbe::capture(self, &ipc_action);
        // This action didn't come from an input, so just use the current time.
        self.do_action(action, false, InputTime::now());
        probe.map(|probe| probe.finish(self))
    }
}

#[derive(Debug, Clone, Copy)]
enum ProbedWindowState {
    Pending(u64),
    Already(u64),
    Missing,
    Blocked(u64),
}

#[derive(Debug, Clone, Copy)]
enum WindowActionProbe {
    Minimize {
        requested_id: Option<u64>,
        state: ProbedWindowState,
    },
    Restore {
        requested_id: u64,
        state: ProbedWindowState,
    },
    Close {
        requested_id: u64,
        state: ProbedWindowState,
    },
    Suspend {
        requested_id: u64,
        state: ProbedWindowState,
    },
}

impl WindowActionProbe {
    fn capture(state: &State, action: &Action) -> Option<Self> {
        let layout = &state.niri.layout;
        match action {
            Action::MinimizeWindow { id, .. } => {
                let target_id = id.or_else(|| layout.focus().map(|mapped| mapped.id().get()));
                let state = match target_id {
                    Some(id) if visible_window_exists(state, id) => ProbedWindowState::Pending(id),
                    Some(id) => minimized_family_root_id(state, id)
                        .map(ProbedWindowState::Already)
                        .unwrap_or(ProbedWindowState::Missing),
                    None => ProbedWindowState::Missing,
                };
                Some(Self::Minimize {
                    requested_id: *id,
                    state,
                })
            }
            Action::RestoreWindow { id, .. } => {
                let state = if layout
                    .minimized_windows()
                    .any(|mapped| mapped.id().get() == *id)
                {
                    ProbedWindowState::Pending(*id)
                } else if visible_window_exists(state, *id) {
                    ProbedWindowState::Already(*id)
                } else {
                    ProbedWindowState::Missing
                };
                Some(Self::Restore {
                    requested_id: *id,
                    state,
                })
            }
            Action::SetWindowSuspended { id, suspended } => {
                let state = match find_mapped_by_id(state, *id) {
                    Some(mapped) if mapped.is_suspended() == *suspended => {
                        ProbedWindowState::Already(*id)
                    }
                    Some(_) => ProbedWindowState::Pending(*id),
                    None => ProbedWindowState::Missing,
                };
                Some(Self::Suspend {
                    requested_id: *id,
                    state,
                })
            }
            Action::CloseWindow { id: Some(id) } => {
                let exists = visible_window_exists(state, *id)
                    || layout
                        .minimized_windows()
                        .any(|mapped| mapped.id().get() == *id);
                let state = if state.niri.is_locked() && exists {
                    ProbedWindowState::Blocked(*id)
                } else if exists {
                    ProbedWindowState::Pending(*id)
                } else {
                    ProbedWindowState::Missing
                };
                Some(Self::Close {
                    requested_id: *id,
                    state,
                })
            }
            _ => None,
        }
    }

    fn finish(self, state: &State) -> WindowActionResult {
        match self {
            Self::Minimize {
                requested_id,
                state: ProbedWindowState::Pending(id),
            } => {
                if let Some(root_id) = minimized_family_root_id(state, id) {
                    WindowActionResult {
                        requested_id,
                        window_id: Some(root_id),
                        status: WindowActionStatus::Applied,
                    }
                } else {
                    WindowActionResult {
                        requested_id,
                        window_id: Some(id),
                        status: WindowActionStatus::Blocked,
                    }
                }
            }
            Self::Minimize {
                requested_id,
                state: ProbedWindowState::Already(id),
            } => WindowActionResult {
                requested_id,
                window_id: Some(id),
                status: WindowActionStatus::AlreadyInRequestedState,
            },
            Self::Minimize { requested_id, .. } => WindowActionResult {
                requested_id,
                window_id: None,
                status: WindowActionStatus::WindowNotFound,
            },
            Self::Restore {
                requested_id,
                state: ProbedWindowState::Pending(id),
            } => WindowActionResult {
                requested_id: Some(requested_id),
                window_id: Some(id),
                status: if visible_window_exists(state, id) {
                    WindowActionStatus::Applied
                } else {
                    WindowActionStatus::Blocked
                },
            },
            Self::Restore {
                requested_id,
                state: ProbedWindowState::Already(id),
            } => WindowActionResult {
                requested_id: Some(requested_id),
                window_id: Some(id),
                status: WindowActionStatus::AlreadyInRequestedState,
            },
            Self::Restore { requested_id, .. } => WindowActionResult {
                requested_id: Some(requested_id),
                window_id: None,
                status: WindowActionStatus::WindowNotFound,
            },
            Self::Suspend {
                requested_id,
                state: ProbedWindowState::Pending(id),
            } => WindowActionResult {
                requested_id: Some(requested_id),
                window_id: Some(id),
                status: WindowActionStatus::Applied,
            },
            Self::Suspend {
                requested_id,
                state: ProbedWindowState::Already(id),
            } => WindowActionResult {
                requested_id: Some(requested_id),
                window_id: Some(id),
                status: WindowActionStatus::AlreadyInRequestedState,
            },
            Self::Suspend { requested_id, .. } => WindowActionResult {
                requested_id: Some(requested_id),
                window_id: None,
                status: WindowActionStatus::WindowNotFound,
            },
            Self::Close {
                requested_id,
                state: ProbedWindowState::Pending(id),
            } => WindowActionResult {
                requested_id: Some(requested_id),
                window_id: Some(id),
                status: WindowActionStatus::CloseRequested,
            },
            Self::Close {
                requested_id,
                state: ProbedWindowState::Blocked(id),
            } => WindowActionResult {
                requested_id: Some(requested_id),
                window_id: Some(id),
                status: WindowActionStatus::Blocked,
            },
            Self::Close { requested_id, .. } => WindowActionResult {
                requested_id: Some(requested_id),
                window_id: None,
                status: WindowActionStatus::WindowNotFound,
            },
        }
    }
}

/// A mapped window by id, visible or minimized (including transient descendants).
fn find_mapped_by_id(state: &State, id: u64) -> Option<&Mapped> {
    let layout = &state.niri.layout;
    layout
        .windows()
        .map(|(_, mapped)| mapped)
        .chain(layout.minimized_windows_with_descendants())
        .find(|mapped| mapped.id().get() == id)
}

fn visible_window_exists(state: &State, id: u64) -> bool {
    state
        .niri
        .layout
        .windows()
        .any(|(_, mapped)| mapped.id().get() == id)
}

fn minimized_family_root_id(state: &State, id: u64) -> Option<u64> {
    let layout = &state.niri.layout;
    let mapped = layout
        .minimized_windows_with_descendants()
        .find(|mapped| mapped.id().get() == id)?;
    layout
        .minimized_group_leader(&mapped.window)
        .map(|leader| leader.id().get())
}

fn validate_action(action: &Action) -> Result<(), String> {
    if let Action::Screenshot { path, .. }
    | Action::ScreenshotScreen { path, .. }
    | Action::ScreenshotWindow { path, .. }
    | Action::LoadConfigFile { path } = action
    {
        if let Some(path) = path {
            // Relative paths are resolved against the niri compositor's working directory, which
            // is almost certainly not what you want.
            if !Path::new(path).is_absolute() {
                return Err(format!("path must be absolute: {path}"));
            }
        }
    }

    if let Action::SetMinimizeDropAnchor { anchor } = action {
        if !anchor.is_well_formed() {
            return Err(String::from(
                "anchor needs an output name and a finite rectangle with positive width and height",
            ));
        }
    }

    if let Action::LoadConfigFile { path: Some(path) } = action {
        let p = Path::new(path);
        if !p.is_file() {
            return Err(format!("path does not point to a file: {path}"));
        }
    }

    Ok(())
}

async fn handle_event_stream_client(client: EventStreamClient) -> anyhow::Result<()> {
    let EventStreamClient {
        events,
        disconnect,
        mut write,
    } = client;

    while let Ok(event) = events.recv().await {
        let mut buf = serde_json::to_vec(&event).context("error formatting event")?;
        buf.push(b'\n');

        let res = select_biased! {
            _ = disconnect.recv().fuse() => return Ok(()),
            res = write.write_all(&buf).fuse() => res,
        };

        match res {
            Ok(()) => (),
            // Normal client disconnection.
            Err(err) if err.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            res @ Err(_) => res.context("error writing event")?,
        }
    }

    Ok(())
}

fn make_ipc_window(
    mapped: &Mapped,
    workspace_id: Option<WorkspaceId>,
    layout: WindowLayout,
) -> niri_ipc::Window {
    with_toplevel_role(mapped.toplevel(), |role| niri_ipc::Window {
        id: mapped.id().get(),
        title: role.title.clone(),
        app_id: role.app_id.clone(),
        pid: mapped.credentials().map(|c| c.pid),
        workspace_id: workspace_id.map(|id| id.get()),
        is_focused: mapped.is_focused(),
        is_floating: mapped.is_floating(),
        is_urgent: mapped.is_urgent(),
        is_suspended: mapped.is_suspended(),
        is_unresponsive: mapped.is_unresponsive(),
        layout,
        focus_timestamp: mapped.get_focus_timestamp().map(Timestamp::from),
    })
}

fn make_ipc_minimized_window(mapped: &Mapped) -> niri_ipc::MinimizedWindow {
    with_toplevel_role(mapped.toplevel(), |role| niri_ipc::MinimizedWindow {
        id: mapped.id().get(),
        title: role.title.clone(),
        app_id: role.app_id.clone(),
        pid: mapped.credentials().map(|c| c.pid),
        is_urgent: mapped.is_urgent(),
        is_suspended: mapped.is_suspended(),
        is_unresponsive: mapped.is_unresponsive(),
        focus_timestamp: mapped.get_focus_timestamp().map(Timestamp::from),
    })
}

impl State {
    pub fn ipc_keyboard_layouts_changed(&mut self) {
        let keyboard = self.niri.seat.get_keyboard().unwrap();
        let keyboard_layouts = keyboard.with_xkb_state(self, |context| {
            let xkb = context.xkb().lock().unwrap();
            let layouts = xkb.layouts();
            KeyboardLayouts {
                names: layouts
                    .map(|layout| xkb.layout_name(layout).to_owned())
                    .collect(),
                current_idx: xkb.active_layout().0 as u8,
            }
        });

        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.keyboard_layouts;

        let event = Event::KeyboardLayoutsChanged { keyboard_layouts };
        state.apply(event.clone());
        server.send_event(event);
    }

    pub fn ipc_refresh_keyboard_layout_index(&mut self) {
        let keyboard = self.niri.seat.get_keyboard().unwrap();
        let idx = keyboard.with_xkb_state(self, |context| {
            let xkb = context.xkb().lock().unwrap();
            xkb.active_layout().0 as u8
        });

        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.keyboard_layouts;

        if state.keyboard_layouts.as_ref().unwrap().current_idx == idx {
            return;
        }

        let event = Event::KeyboardLayoutSwitched { idx };
        state.apply(event.clone());
        server.send_event(event);
    }

    pub fn ipc_refresh_layout(&mut self) {
        self.ipc_refresh_workspaces();
        self.ipc_refresh_windows();
        self.ipc_refresh_minimized_windows();
        self.ipc_refresh_overview();
    }

    fn ipc_refresh_workspaces(&mut self) {
        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let _span = tracy_client::span!("State::ipc_refresh_workspaces");

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.workspaces;

        let mut events = Vec::new();
        let layout = &self.niri.layout;
        let focused_ws_id = layout.active_workspace().map(|ws| ws.id().get());

        // Check for workspace changes.
        let mut seen = HashSet::new();
        let mut need_workspaces_changed = false;
        for (mon, ws_idx, ws) in layout.workspaces() {
            let id = ws.id().get();
            seen.insert(id);

            let Some(ipc_ws) = state.workspaces.get(&id) else {
                // A new workspace was added.
                need_workspaces_changed = true;
                break;
            };

            // Check for any changes that we can't signal as individual events.
            let output_name = mon.map(|mon| mon.output_name());
            if ipc_ws.idx != u8::try_from(ws_idx + 1).unwrap_or(u8::MAX)
                || ipc_ws.name.as_ref() != ws.name()
                || ipc_ws.output.as_ref() != output_name
            {
                need_workspaces_changed = true;
                break;
            }

            let active_window_id = ws.active_window().map(|win| win.id().get());
            if ipc_ws.active_window_id != active_window_id {
                events.push(Event::WorkspaceActiveWindowChanged {
                    workspace_id: id,
                    active_window_id,
                });
            }

            // Check if this workspace urgent state changed.
            let urgent = ws.is_urgent();
            if urgent != ipc_ws.is_urgent {
                events.push(Event::WorkspaceUrgencyChanged { id, urgent });
            }

            // Check if this workspace became focused.
            let is_focused = Some(id) == focused_ws_id;
            if is_focused && !ipc_ws.is_focused {
                events.push(Event::WorkspaceActivated { id, focused: true });
                continue;
            }

            // Check if this workspace became active.
            let is_active = mon.is_some_and(|mon| mon.active_workspace_idx() == ws_idx);
            if is_active && !ipc_ws.is_active {
                events.push(Event::WorkspaceActivated { id, focused: false });
            }
        }

        // Check if any workspaces were removed.
        if !need_workspaces_changed && state.workspaces.keys().any(|id| !seen.contains(id)) {
            need_workspaces_changed = true;
        }

        if need_workspaces_changed {
            events.clear();

            let workspaces = layout
                .workspaces()
                .map(|(mon, ws_idx, ws)| {
                    let id = ws.id().get();
                    Workspace {
                        id,
                        idx: u8::try_from(ws_idx + 1).unwrap_or(u8::MAX),
                        name: ws.name().cloned(),
                        output: mon.map(|mon| mon.output_name().clone()),
                        is_urgent: ws.is_urgent(),
                        is_active: mon.is_some_and(|mon| mon.active_workspace_idx() == ws_idx),
                        is_focused: Some(id) == focused_ws_id,
                        active_window_id: ws.active_window().map(|win| win.id().get()),
                    }
                })
                .collect();

            events.push(Event::WorkspacesChanged { workspaces });
        }

        for event in events {
            state.apply(event.clone());
            server.send_event(event);
        }
    }

    fn ipc_refresh_windows(&mut self) {
        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let _span = tracy_client::span!("State::ipc_refresh_windows");

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.windows;

        let mut events = Vec::new();
        let layout = &self.niri.layout;

        let mut batch_change_layouts: Vec<(u64, WindowLayout)> = Vec::new();

        // Check for window changes.
        let mut seen = HashSet::new();
        let mut focused_id = None;
        layout.with_windows(|mapped, _, ws_id, window_layout| {
            let id = mapped.id().get();
            seen.insert(id);

            if mapped.is_focused() {
                focused_id = Some(id);
            }

            let Some(ipc_win) = state.windows.get(&id) else {
                let window = make_ipc_window(mapped, ws_id, window_layout);
                events.push(Event::WindowOpenedOrChanged { window });
                return;
            };

            let workspace_id = ws_id.map(|id| id.get());
            let mut changed = ipc_win.workspace_id != workspace_id
                || ipc_win.is_floating != mapped.is_floating()
                || ipc_win.is_suspended != mapped.is_suspended()
                || ipc_win.is_unresponsive != mapped.is_unresponsive();

            changed |= with_toplevel_role(mapped.toplevel(), |role| {
                ipc_win.title != role.title || ipc_win.app_id != role.app_id
            });

            if changed {
                let window = make_ipc_window(mapped, ws_id, window_layout);
                events.push(Event::WindowOpenedOrChanged { window });
                return;
            }

            if ipc_win.layout != window_layout {
                batch_change_layouts.push((id, window_layout));
            }

            if mapped.is_focused() && !ipc_win.is_focused {
                events.push(Event::WindowFocusChanged { id: Some(id) });
            }

            let focus_timestamp = mapped.get_focus_timestamp().map(Timestamp::from);
            if focus_timestamp != ipc_win.focus_timestamp {
                events.push(Event::WindowFocusTimestampChanged {
                    id,
                    focus_timestamp,
                });
            }

            let urgent = mapped.is_urgent();
            if urgent != ipc_win.is_urgent {
                events.push(Event::WindowUrgencyChanged { id, urgent })
            }
        });

        // It might make sense to push layout changes after closed windows (since windows about to
        // be closed will occupy the same column/tile positions as the window that moved into this
        // vacated space), but also we are already pushing some layout changes in
        // WindowOpenedOrChanged above, meaning that the receiving end has to handle this case
        // anyway.
        if !batch_change_layouts.is_empty() {
            events.push(Event::WindowLayoutsChanged {
                changes: batch_change_layouts,
            });
        }

        // Check for closed windows.
        let mut ipc_focused_id = None;
        for (id, ipc_win) in &state.windows {
            if !seen.contains(id) {
                events.push(Event::WindowClosed { id: *id });
            }

            if ipc_win.is_focused {
                ipc_focused_id = Some(id);
            }
        }

        // Extra check for focus becoming None, since the checks above only work for focus becoming
        // a different window.
        if focused_id.is_none() && ipc_focused_id.is_some() {
            events.push(Event::WindowFocusChanged { id: None });
        }

        for event in events {
            state.apply(event.clone());
            server.send_event(event);
        }
    }

    fn ipc_refresh_minimized_windows(&mut self) {
        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let windows = self
            .niri
            .layout
            .minimized_windows()
            .map(make_ipc_minimized_window)
            .collect::<Vec<_>>();

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.minimized_windows;
        if state.windows == windows {
            return;
        }

        let event = Event::MinimizedWindowsChanged { windows };
        state.apply(event.clone());
        server.send_event(event);
    }

    /// Reports interactive window moves, while the `minimize-drop-zone` block is configured.
    ///
    /// A move that began with the overview open is not reported at all. The "ended by
    /// minimizing" fact is taken here on every refresh, so a stale value never marks a later move.
    pub fn ipc_refresh_interactive_move(&mut self) {
        let minimized_id = self.niri.interactive_move_minimized_window.take();
        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let now = if self.niri.config.borrow().minimize_drop_zone.is_some()
            && !self.niri.layout.interactive_move_began_in_overview()
        {
            self.niri
                .layout
                .interactive_move_pointer()
                .zip(self.niri.layout.interactive_moving_window())
                .map(|((output, _), mapped)| MoveSnapshot {
                    window: mapped.id().get(),
                    output: output.name(),
                    in_zone: self.niri.layout.interactive_move_in_drop_zone(),
                })
        } else {
            None
        };

        let mut prev = server.move_snapshot.borrow_mut();
        let minimized = prev
            .as_ref()
            .is_some_and(|prev| minimized_id == Some(prev.window));
        let events = move_events(prev.as_ref(), now.as_ref(), minimized);
        *prev = now;
        drop(prev);

        for event in events {
            server.send_event(event);
        }
    }

    /// Reports, per output, whether a window covers the minimize shelf. Does nothing without the
    /// `minimize-shelf` config block, and empties what was kept when the block goes away.
    pub fn ipc_refresh_minimize_shelf(&mut self) {
        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.minimize_shelf;

        let Some(shelf) = self.niri.config.borrow().minimize_shelf else {
            state.covered.clear();
            return;
        };

        let now: Vec<_> = self
            .niri
            .layout
            .minimize_shelf_covered(shelf.width.0)
            .collect();

        // Outputs that went away are forgotten without an event.
        state
            .covered
            .retain(|name, _| now.iter().any(|(output, _)| output == name));

        for (output, covered) in now {
            if state.covered.get(&output) == Some(&covered) {
                continue;
            }

            let event = Event::MinimizeShelfChanged { output, covered };
            state.apply(event.clone());
            server.send_event(event);
        }
    }

    pub fn ipc_binding_mode_changed(&mut self) {
        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.binding_mode;
        let mode = self.niri.binding_mode.clone();

        if state.mode == mode {
            return;
        }

        let event = Event::BindingModeChanged { mode };
        state.apply(event.clone());
        server.send_event(event);
    }

    pub fn ipc_refresh_overview(&mut self) {
        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.overview;
        let is_open = self.niri.layout.is_overview_open();

        if state.is_open == is_open {
            return;
        }

        let event = Event::OverviewOpenedOrClosed { is_open };
        state.apply(event.clone());
        server.send_event(event);
    }

    pub fn ipc_refresh_casts(&mut self) {
        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let _span = tracy_client::span!("State::ipc_refresh_casts");

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.casts;

        let mut events = Vec::new();
        let mut seen = HashSet::new();

        // Check PipeWire screencasts.
        #[cfg(feature = "xdp-gnome-screencast")]
        {
            // Check pending dynamic casts.
            for pending in &self.niri.casting.pending_dynamic_casts {
                let stream_id = pending.stream_id.get();
                seen.insert(stream_id);

                // Pending dynamic casts don't change any properties, so we only need to check if
                // it's missing from the state.
                if !state.casts.contains_key(&stream_id) {
                    let cast = niri_ipc::Cast {
                        session_id: pending.session_id.get(),
                        stream_id,
                        kind: niri_ipc::CastKind::PipeWire,
                        target: niri_ipc::CastTarget::Nothing {},
                        is_dynamic_target: true,
                        is_active: false,
                        pid: None,
                        pw_node_id: None,
                    };
                    events.push(Event::CastStartedOrChanged { cast });
                }
            }

            // Check active casts.
            for cast in &self.niri.casting.casts {
                let stream_id = cast.stream_id.get();
                seen.insert(stream_id);

                let pw_node_id = cast.node_id();
                if state.casts.get(&stream_id).is_none_or(|existing| {
                    // Only these properties can change.
                    existing.is_active != cast.is_active()
                        || !cast.target.matches(&existing.target)
                        || existing.pw_node_id != pw_node_id
                }) {
                    let cast = niri_ipc::Cast {
                        session_id: cast.session_id.get(),
                        stream_id,
                        kind: niri_ipc::CastKind::PipeWire,
                        target: cast.target.make_ipc(),
                        is_dynamic_target: cast.dynamic_target,
                        is_active: cast.is_active(),
                        pid: None,
                        pw_node_id,
                    };
                    events.push(Event::CastStartedOrChanged { cast });
                }
            }
        }

        // Check screencopy casts.
        //
        // First, clear expired casts. Ideally we'd have a deadline timer, but our 1 second frame
        // callback timer calls refresh regularly, so that's fine as is.
        self.niri.screencopy_state.clear_expired_casts();

        for queue in self.niri.screencopy_state.queues() {
            if let Some(cast_info) = queue.cast() {
                let stream_id = cast_info.stream_id.get();
                seen.insert(stream_id);

                if state.casts.get(&stream_id).is_none_or(|existing| {
                    // Only this property can change.
                    match &existing.target {
                        niri_ipc::CastTarget::Output { name } => *name != cast_info.output_name,
                        _ => true,
                    }
                }) {
                    let cast = niri_ipc::Cast {
                        session_id: cast_info.session_id.get(),
                        stream_id,
                        kind: niri_ipc::CastKind::WlrScreencopy,
                        target: niri_ipc::CastTarget::Output {
                            name: cast_info.output_name.clone(),
                        },
                        is_dynamic_target: false,
                        is_active: true,
                        pid: queue.credentials().map(|creds| creds.pid),
                        pw_node_id: None,
                    };
                    events.push(Event::CastStartedOrChanged { cast });
                }
            }
        }

        // Check ext-image-copy-capture casts.
        //
        // Unlike wlr-screencopy, a session is an explicit protocol object, so
        // the cast lifetime is tied to it. Dead sessions are already dropped by
        // refresh_image_copy_capture(), which runs before this. Sessions which
        // have requested only one frame are screenshots, not casts.
        let output_sessions = self
            .niri
            .image_copy_sessions
            .iter()
            .filter(|s| s.is_cast())
            .map(|s| {
                (
                    niri_ipc::CastKind::ExtImageCopyCapture,
                    s.session_id,
                    s.stream_id,
                    s.session.source(),
                    s.credentials,
                )
            });
        let cursor_sessions = self
            .niri
            .image_copy_cursor_sessions
            .iter()
            .filter(|s| s.is_cast())
            .map(|s| {
                (
                    niri_ipc::CastKind::ExtImageCopyCaptureCursor,
                    s.session_id,
                    s.stream_id,
                    s.session.source(),
                    s.credentials,
                )
            });
        for (kind, session_id, stream_id, source, credentials) in
            output_sessions.chain(cursor_sessions)
        {
            let target = if let Some(output) = source_output(&source) {
                niri_ipc::CastTarget::Output {
                    name: output.name(),
                }
            } else if let Some(id) = source_mapped_id(&source) {
                niri_ipc::CastTarget::Window { id: id.get() }
            } else {
                niri_ipc::CastTarget::Nothing {}
            };

            let stream_id = stream_id.get();
            seen.insert(stream_id);

            if !state.casts.contains_key(&stream_id) {
                let cast = niri_ipc::Cast {
                    session_id: session_id.get(),
                    stream_id,
                    kind,
                    target,
                    is_dynamic_target: false,
                    is_active: true,
                    pid: credentials.map(|creds| creds.pid),
                    pw_node_id: None,
                };
                events.push(Event::CastStartedOrChanged { cast });
            }
        }

        // Check for stopped casts.
        for stream_id in state.casts.keys() {
            if !seen.contains(stream_id) {
                events.push(Event::CastStopped {
                    stream_id: *stream_id,
                });
            }
        }

        for event in events {
            state.apply(event.clone());
            server.send_event(event);
        }
    }

    pub fn ipc_refresh_touchpad(&mut self) {
        let Some(server) = &self.niri.ipc_server else {
            return;
        };

        let mut state = server.event_stream_state.borrow_mut();
        let state = &mut state.touchpad;
        let on = !self.niri.touchpad_disabled_by_toggle;

        if state.on == on {
            return;
        }

        let event = Event::TouchpadToggled { on };
        state.apply(event.clone());
        server.send_event(event);
    }

    pub fn ipc_config_loaded(&mut self, failed: bool) {
        let Some(server) = &self.niri.ipc_server else {
            return;
        };
        let mut state = server.event_stream_state.borrow_mut();

        let event = Event::ConfigLoaded { failed };
        state.apply(event.clone());
        server.send_event(event);
    }

    pub fn ipc_screenshot_taken(&mut self, path: Option<String>) {
        let Some(server) = &self.niri.ipc_server else {
            return;
        };
        let mut state = server.event_stream_state.borrow_mut();

        let event = Event::ScreenshotCaptured { path };
        state.apply(event.clone());
        server.send_event(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ill_formed_drop_anchor_is_refused() {
        let anchor = |output: &str, x: f64, width: f64| Action::SetMinimizeDropAnchor {
            anchor: niri_ipc::BubbleAnchor {
                output: output.to_owned(),
                x,
                y: 300.,
                width,
                height: 108.,
            },
        };
        assert!(validate_action(&anchor("DP-1", 20., 160.)).is_ok());
        assert!(validate_action(&anchor("DP-1", 20., 0.)).is_err());
        assert!(validate_action(&anchor("DP-1", f64::NAN, 160.)).is_err());
        assert!(validate_action(&anchor("", 20., 160.)).is_err());
        assert!(validate_action(&Action::ClearMinimizeDropAnchor {
            output: String::new()
        })
        .is_ok());
    }

    /// `Event` has no `PartialEq` upstream; events are compared through their `Debug` form.
    #[derive(Debug)]
    struct Evs(Vec<Event>);

    impl PartialEq for Evs {
        fn eq(&self, other: &Self) -> bool {
            format!("{:?}", self.0) == format!("{:?}", other.0)
        }
    }

    fn snap(window: u64, output: &str, in_zone: bool) -> MoveSnapshot {
        MoveSnapshot {
            window,
            output: output.to_owned(),
            in_zone,
        }
    }

    fn started(window: u64, output: &str, in_zone: bool) -> Event {
        Event::InteractiveMoveStarted {
            window,
            output: output.to_owned(),
            in_zone,
        }
    }

    #[test]
    fn a_new_move_starts() {
        let events = move_events(None, Some(&snap(7, "DP-1", false)), false);
        assert_eq!(Evs(events), Evs(vec![started(7, "DP-1", false)]));
    }

    #[test]
    fn an_unchanged_move_is_silent() {
        let s = snap(7, "DP-1", true);
        assert!(move_events(Some(&s), Some(&s), false).is_empty());
        assert!(move_events(None, None, false).is_empty());
        assert!(move_events(None, None, true).is_empty());
    }

    #[test]
    fn a_new_output_or_zone_flag_changes_the_move() {
        let prev = snap(7, "DP-1", false);
        for now in [snap(7, "DP-2", false), snap(7, "DP-1", true)] {
            let events = move_events(Some(&prev), Some(&now), false);
            assert_eq!(
                Evs(events),
                Evs(vec![Event::InteractiveMoveChanged {
                    window: 7,
                    output: now.output.clone(),
                    in_zone: now.in_zone,
                }])
            );
        }
    }

    #[test]
    fn a_move_ends_with_how_it_ended() {
        let prev = snap(7, "DP-1", true);
        for minimized in [true, false] {
            assert_eq!(
                Evs(move_events(Some(&prev), None, minimized)),
                Evs(vec![Event::InteractiveMoveEnded {
                    window: 7,
                    minimized
                }])
            );
        }
    }

    #[test]
    fn another_window_ends_the_old_move_and_starts_the_new_one() {
        let a = snap(7, "DP-1", true);
        let b = snap(8, "DP-1", false);
        assert_eq!(
            Evs(move_events(Some(&a), Some(&b), false)),
            Evs(vec![
                Event::InteractiveMoveEnded {
                    window: 7,
                    minimized: false
                },
                started(8, "DP-1", false),
            ])
        );
    }
}
