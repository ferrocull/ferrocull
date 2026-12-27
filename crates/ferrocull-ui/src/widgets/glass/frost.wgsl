// Blurs a copy of what is already drawn and composes a glass surface from it.
// Colors are mixed in sRGB, where the tint was chosen, whatever the target's
// encoding.

struct Uniforms {
    // The step between two samples of a blur pass, in texture coordinates.
    step: vec2f,
    // Size of the copied region, in physical pixels like everything below.
    region: vec2f,
    // Position and size of the surface inside the region.
    surface: vec4f,
    // The tint, and how much of it covers the backdrop.
    tint: vec4f,
    // Corner radius, backdrop limit, 1 for a light surface, 1 for an sRGB target.
    shape: vec4f,
    // Shadow opacity, blur and drop, then the backdrop's saturation.
    shadow: vec4f,
    // How far the surface has faded in, then padding.
    shown: vec4f,
}

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

// One triangle that covers the viewport.
@vertex
fn cover(@builtin(vertex_index) index: u32) -> Vertex {
    var corners = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    let corner = corners[index];
    var out: Vertex;
    out.position = vec4f(corner, 0.0, 1.0);
    out.uv = vec2f((corner.x + 1.0) * 0.5, (1.0 - corner.y) * 0.5);
    return out;
}

@fragment
fn blur(in: Vertex) -> @location(0) vec4f {
    var color = vec4f(0.0);
    var total = 0.0;
    for (var i = -10; i <= 10; i++) {
        let weight = exp(-f32(i * i) / 40.0);
        color += textureSample(source, linear_sampler, in.uv + u.step * f32(i)) * weight;
        total += weight;
    }
    return color / total;
}

fn encoded(c: vec3f) -> vec3f {
    let high = 1.055 * pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055;
    let srgb = select(high, c * 12.92, c <= vec3f(0.0031308));
    return select(c, srgb, u.shape.w > 0.5);
}

fn decoded(c: vec3f) -> vec3f {
    let high = pow((c + 0.055) / 1.055, vec3f(2.4));
    let linear = select(high, c / 12.92, c <= vec3f(0.04045));
    return select(c, linear, u.shape.w > 0.5);
}

// Signed distance to the surface's rounded outline.
fn outline(point: vec2f) -> f32 {
    let half_size = u.surface.zw * 0.5;
    let corner = abs(point - u.surface.xy - half_size) - half_size + u.shape.x;
    return length(max(corner, vec2f(0.0))) + min(max(corner.x, corner.y), 0.0) - u.shape.x;
}

fn composed(color: vec3f, uv: vec2f) -> vec4f {
    let point = uv * u.region;
    let distance = outline(point);
    let coverage = clamp(0.5 - distance, 0.0, 1.0);
    let dropped = outline(point - vec2f(0.0, u.shadow.z));
    let shadow = u.shadow.x * (1.0 - smoothstep(-u.shadow.y, u.shadow.y, dropped));

    // A hairline of light along the edge, stronger at the top.
    let height = (point.y - u.surface.y) / u.surface.w;
    let edge = clamp(1.0 - abs(distance + 0.75), 0.0, 1.0);
    let light = mix(vec2f(0.10, 0.04), vec2f(0.50, 0.20), u.shape.z);
    let lit = color + vec3f(edge * mix(light.x, light.y, height));

    return vec4f(decoded(min(lit, vec3f(1.0))) * coverage, coverage + (1.0 - coverage) * shadow);
}

@fragment
fn glass(in: Vertex) -> @location(0) vec4f {
    var color = encoded(textureSample(source, linear_sampler, in.uv).rgb);
    let grey = vec3f(dot(color, vec3f(0.2126, 0.7152, 0.0722)));
    color = mix(grey, color, u.shadow.w);
    // Holds bright photographs back under a dark surface and dark ones under a
    // light surface, so text on it keeps its contrast.
    let limit = vec3f(u.shape.y);
    color = select(min(color, limit), max(color, limit), u.shape.z > 0.5);
    return composed(mix(color, u.tint.rgb, u.tint.a), in.uv);
}

@fragment
fn solid(in: Vertex) -> @location(0) vec4f {
    return composed(u.tint.rgb, in.uv);
}

// The untouched backdrop over the finished surface: what fades it in and out.
@fragment
fn veil(in: Vertex) -> @location(0) vec4f {
    let opacity = 1.0 - u.shown.x;
    return vec4f(textureSample(source, linear_sampler, in.uv).rgb * opacity, opacity);
}
