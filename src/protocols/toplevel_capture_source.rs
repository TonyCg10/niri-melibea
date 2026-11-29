//! The foreign-toplevel image capture source manager, served by the fork because it has its own
//! foreign-toplevel list, which smithay's source manager does not know.

use smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server::ext_foreign_toplevel_image_capture_source_manager_v1::{
    self, ExtForeignToplevelImageCaptureSourceManagerV1,
};
use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New,
};
use smithay::wayland::image_capture_source::{ImageCaptureSource, ImageCaptureSourceData};

use crate::window::mapped::MappedId;

const VERSION: u32 = 1;

/// The window a capture source names, kept in the source's user data.
pub struct CaptureWindow(pub MappedId);

pub struct ToplevelCaptureSourceState;

pub trait ToplevelCaptureSourceHandler {
    /// The window behind a foreign-toplevel handle, if it still has one.
    fn toplevel_window(&self, handle: &ExtForeignToplevelHandleV1) -> Option<MappedId>;
}

pub struct ToplevelCaptureSourceGlobalData {
    filter: Box<dyn for<'c> Fn(&'c Client) -> bool + Send + Sync>,
}

impl ToplevelCaptureSourceState {
    pub fn new<D, F>(display: &DisplayHandle, filter: F) -> Self
    where
        D: GlobalDispatch<
            ExtForeignToplevelImageCaptureSourceManagerV1,
            ToplevelCaptureSourceGlobalData,
        >,
        D: 'static,
        F: Fn(&Client) -> bool + Send + Sync + 'static,
    {
        let global_data = ToplevelCaptureSourceGlobalData {
            filter: Box::new(filter),
        };
        display.create_global::<D, ExtForeignToplevelImageCaptureSourceManagerV1, _>(
            VERSION,
            global_data,
        );
        Self
    }
}

impl<D>
    GlobalDispatch<
        ExtForeignToplevelImageCaptureSourceManagerV1,
        ToplevelCaptureSourceGlobalData,
        D,
    > for ToplevelCaptureSourceState
where
    D: GlobalDispatch<
        ExtForeignToplevelImageCaptureSourceManagerV1,
        ToplevelCaptureSourceGlobalData,
    >,
    D: Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()>,
    D: 'static,
{
    fn bind(
        _state: &mut D,
        _dh: &DisplayHandle,
        _client: &Client,
        manager: New<ExtForeignToplevelImageCaptureSourceManagerV1>,
        _global_data: &ToplevelCaptureSourceGlobalData,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(manager, ());
    }

    fn can_view(client: Client, global_data: &ToplevelCaptureSourceGlobalData) -> bool {
        (global_data.filter)(&client)
    }
}

impl<D> Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, (), D>
    for ToplevelCaptureSourceState
where
    D: Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()>,
    D: Dispatch<ExtImageCaptureSourceV1, ImageCaptureSourceData>,
    D: ToplevelCaptureSourceHandler,
    D: 'static,
{
    fn request(
        state: &mut D,
        _client: &Client,
        _manager: &ExtForeignToplevelImageCaptureSourceManagerV1,
        request: ext_foreign_toplevel_image_capture_source_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        match request {
            ext_foreign_toplevel_image_capture_source_manager_v1::Request::CreateSource {
                source,
                toplevel_handle,
            } => {
                let capture_source = ImageCaptureSource::new();
                if let Some(window) = state.toplevel_window(&toplevel_handle) {
                    capture_source
                        .user_data()
                        .insert_if_missing(|| CaptureWindow(window));
                }

                let resource = data_init.init(
                    source,
                    ImageCaptureSourceData {
                        source: capture_source.clone(),
                    },
                );
                capture_source.add_instance(&resource);
            }
            ext_foreign_toplevel_image_capture_source_manager_v1::Request::Destroy => {}
            _ => unreachable!(),
        }
    }
}

#[macro_export]
macro_rules! delegate_toplevel_capture_source {
    ($(@<$( $lt:tt $( : $clt:tt $(+ $dlt:tt )* )? ),+>)? $ty: ty) => {
        smithay::reexports::wayland_server::delegate_global_dispatch!($(@< $( $lt $( : $clt $(+ $dlt )* )? ),+ >)? $ty: [
            smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1: $crate::protocols::toplevel_capture_source::ToplevelCaptureSourceGlobalData
        ] => $crate::protocols::toplevel_capture_source::ToplevelCaptureSourceState);

        smithay::reexports::wayland_server::delegate_dispatch!($(@< $( $lt $( : $clt $(+ $dlt )* )? ),+ >)? $ty: [
            smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1: ()
        ] => $crate::protocols::toplevel_capture_source::ToplevelCaptureSourceState);
    };
}
