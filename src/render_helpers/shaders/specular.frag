#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

precision highp float;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// Opacity of the light on top-facing (x) and bottom-facing (y) edges.
uniform vec2 light;
// One mask texel in texture coordinates; the mask has one texel per logical pixel.
uniform vec2 texel;
// Scale of the output the element is drawn on.
uniform float out_scale;

// Width of the lit stroke inside the outline, in logical pixels.
const float LINE_WIDTH = 1.2;
// Gaussian smoothing of the mask, in logical pixels: 1 / (2 sigma^2) and 1 / sigma^2.
const float SIGMA = 1.6;
const float INV_2S2 = 1.0 / (2.0 * SIGMA * SIGMA);
const float INV_S2 = 1.0 / (SIGMA * SIGMA);

void main() {
    // One loop over a 7x7 kernel gives the smoothed mask and its gradient.
    float w_sum = 0.0;
    float b_sum = 0.0;
    vec2 g_sum = vec2(0.0);
    for (int j = -3; j <= 3; j++) {
        float fj = float(j);
        float wy = exp(-fj * fj * INV_2S2);
        for (int i = -3; i <= 3; i++) {
            float fi = float(i);
            float w = wy * exp(-fi * fi * INV_2S2);
            float m = texture2D(tex, v_coords + vec2(fi, fj) * texel).r;
            w_sum += w;
            b_sum += w * m;
            g_sum += w * m * vec2(fi, fj);
        }
    }

    // Smoothed mask, and its gradient per logical pixel. The v_coords y axis points down the
    // screen, so g.y > 0 on a top edge (the mask grows downwards there).
    float b = b_sum / w_sum;
    vec2 g = g_sum * INV_S2 / w_sum;

    float len = length(g);
    if (len < 1e-4)
        discard;

    // Distance inside the outline in logical pixels, and the stroke's coverage.
    float d = (b - 0.5) / len;
    float cov = clamp(d * out_scale + 0.5, 0.0, 1.0)
        * clamp((LINE_WIDTH - d) * out_scale + 0.5, 0.0, 1.0);

    // 1 on a top edge, -1 on a bottom edge.
    float up = g.y / len;
    float a;
    if (up > 0.0)
        a = light.x * up * up;
    else
        a = light.y * clamp((-up - 0.5) / 0.5, 0.0, 1.0);

    // Premultiplied white.
    vec4 color = vec4(cov * a) * alpha;

#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
