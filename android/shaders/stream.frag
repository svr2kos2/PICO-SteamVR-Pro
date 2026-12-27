#version 450
layout(location=0) in vec3 ray;
layout(location=0) out vec4 color;
layout(binding=0) uniform sampler2D video;
layout(push_constant) uniform Params {
    vec4 fov;
    vec4 rotation;
    vec4 eye;        // target position in source eye space, eye index
    vec4 optics;     // accepted signed tangents L R U D
    vec4 packing;    // reference-grid origin and actual encoded eye dimensions
    vec4 crop;       // normalized decoder crop
    vec4 settings;   // path (1 uniform, 0 wide, -1 detail), inverse depth, inner, outer
};

// The PC maps a packed texel back to a full-resolution ray. Here we need
// the forward integral of that density, with the same two smoothed edges.
vec2 ramp(vec2 t, vec2 w) {
    // A focus touching the edge has zero shoulder and reduces to max(t,0).
    vec2 shoulder=clamp(t+w,vec2(0.),2.*w);
    return max(t-w,vec2(0.)) + shoulder*shoulder/(4.*max(w,vec2(1e-8)));
}
vec2 packedUV(vec2 p) {
    // FRM9 origins stay on the reference grid for every negotiated scale.
    vec2 a=packing.xy/vec2(3840.,3552.);
    vec2 w1=min(vec2(.035),a);
    vec2 w2=min(vec2(.035),.75-a);
    float inner=settings.z, outer=settings.w;
    vec2 focus=ramp(p-a,w1)-ramp(p-a-.25,w2);
    return (outer*p+(inner-outer)*focus)/(.75*outer+.25*inner);
}

void main() {
    bool detail=settings.x<0.;
    color=vec4(0.,0.,0.,detail?0.:1.);
    if (ray.z>=-.001) return;
    vec2 slope=ray.xy/(-ray.z);
    // With no negotiated depth map, use the 6 m fallback plane for translation.
    slope+=(eye.xy+slope*eye.z)*settings.y;
    vec2 p=(slope-optics.xz)/(optics.yw-optics.xz);
    if (any(lessThan(p,vec2(0.))) || any(greaterThan(p,vec2(1.)))) return;
    // Keep the half-texel guard in decoder pixels even after PC supersampling.
    vec2 pixel=(settings.x>0.?p:packedUV(p))*packing.zw;
    vec2 src=clamp(pixel,vec2(.5),packing.zw-.5)/packing.zw;
    src.x=(eye.w+src.x)*.5;
    vec3 rgb=texture(video,crop.xy+src*crop.zw).rgb;
    vec3 c=clamp(rgb,0.,1.);
    vec3 linear=mix(pow((c+.055)/1.055,vec3(2.4)),c/12.92,lessThanEqual(c,vec3(.04045)));
    float alpha=1.;
    if (detail) {
        // Fade in source space, including the transparent corners of the
        // rotated footprint. Both layers sample exactly the same source ray.
        vec2 rel=p-packing.xy/vec2(3840.,3552.);
        vec2 edge=min(rel,.25-rel);
        vec2 fade=smoothstep(vec2(0.),vec2(.035),edge);
        alpha=fade.x*fade.y;
    }
    color=vec4(linear*alpha,alpha);
}
