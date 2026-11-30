uniform float noise;
uniform float saturation;
uniform vec4 bg_color;
// Falloff (inner, outer) in the same pixels as geo_size; outer <= 0 means off.
uniform vec2 falloff;
uniform float falloff_from;

// Sin-less white noise by David Hoskins (MIT License).
// https://www.shadertoy.com/view/4djSRW
float hash12(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

vec3 saturate(vec3 color, float sat) {
    const vec3 w = vec3(0.2126, 0.7152, 0.0722);
    return mix(vec3(dot(color, w)), color, sat);
}

vec4 postprocess(vec4 color) {
    if (saturation != 1.0) {
        color.rgb = saturate(color.rgb, saturation);
    }

    if (noise > 0.0) {
        vec2 uv = gl_FragCoord.xy;
        color.rgb += (hash12(uv) - 0.5) * noise;
    }

    // Mix bg_color behind the texture (both premultiplied alpha).
    color = color + bg_color * (1.0 - color.a);

    return color;
}

// Fades the effect out from the bottom-left corner of the geometry or from its left edge.
//
// coords are pixels from the top-left corner (y grows down), same as what
// niri_rounding_alpha() gets, so the bottom-left corner is at (0, size.y).
float niri_effect_mask(vec2 coords, vec2 size) {
    if (falloff.y <= 0.0) {
        return 1.0;
    }

    // 0: radial from the bottom-left corner. 1: along x from the left edge.
    float d = falloff_from > 0.5 ? coords.x : distance(coords, vec2(0.0, size.y));
    return 1.0 - smoothstep(falloff.x, falloff.y, d);
}
