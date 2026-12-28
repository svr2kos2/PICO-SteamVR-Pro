#version 450
#ifdef PSVRP_PERIPHERAL_VRS
#extension GL_EXT_fragment_shading_rate : require
#endif
layout(location=0) out vec3 ray;
layout(constant_id=1) const bool legend=false;
layout(constant_id=2) const uint renderSide=1u;
layout(constant_id=3) const uint colorSide=1u;
layout(constant_id=4) const uint outerDensity=400u;
layout(push_constant) uniform View {
    vec4 fov;
    vec4 rotation;
    vec4 optics;
    vec4 packing;
    vec4 crop;
    vec4 settings;
};
// VID4 uses the very same knots as the encoder. Interpolate between
// projected vertices, rather than evaluating the curve per fragment.
vec2 fixedMap(vec2 p) {
    vec2 edge=max(abs(p-.5)-.25,vec2(0.));
    // Quadratic wings join the linear segment at 1/4 and 3/4.
    vec2 d=min(p,1.-p);
    vec2 wing=mix(2.*d*d,1.-2.*d*d,greaterThan(p,vec2(.5)));
    return mix(1.5*p-.25,wing,greaterThan(edge,vec2(0.)));
}
vec2 gridUV(ivec2 i) {
    return vec2(i+1-ivec2(equal(i,ivec2(0)))+ivec2(equal(i,ivec2(30))))/32.;
}
void legendVertex() {
    const ivec2 corner[6]=ivec2[6](ivec2(0,0),ivec2(1,0),ivec2(0,1),
        ivec2(0,1),ivec2(1,0),ivec2(1,1));
    int cell=gl_VertexIndex/6;
    ivec2 origin=ivec2(cell%30,cell/30);
    vec2 uv=gridUV(origin+corner[gl_VertexIndex%6]);
    vec2 t=fixedMap(uv);
    vec2 gaze=fixedMap(packing.xy/float(renderSide));
    vec2 inside=clamp(t-gaze+.1875,0.,.375);
    // In the linear region these give 1:1 centre pixels and 60% or 40% edges.
    vec2 q=outerDensity==600u ? .8*t+(8./15.)*inside : .64*t+.96*inside;
    gl_Position=vec4(uv*2.-1.,0.,1.);
    ray=vec3(q*float(colorSide),1.);
#ifdef PSVRP_PERIPHERAL_VRS
    // Classify the entire cell using this eye's encoded focus. Both triangles
    // stay at 1x1 if any part of the cell overlaps the dense AADT rectangle.
    vec2 lo=fixedMap(gridUV(origin)), hi=fixedMap(gridUV(origin+1));
    if (any(lessThanEqual(hi,gaze-.1875)) || any(greaterThanEqual(lo,gaze+.1875))) {
        gl_PrimitiveShadingRateEXT=gl_ShadingRateFlag2HorizontalPixelsEXT |
                                   gl_ShadingRateFlag2VerticalPixelsEXT;
    }
#endif
}
void projectRay(vec2 uv,out vec3 ray) {
    vec3 d=vec3(mix(fov.x,fov.y,uv.x),mix(fov.z,fov.w,uv.y),-1.);
    vec3 t=2.*cross(rotation.xyz,d);
    ray=d+(rotation.w*t+cross(rotation.xyz,t));
}
void main() {
#ifdef PSVRP_PERIPHERAL_VRS
    gl_PrimitiveShadingRateEXT=0;
#endif
    if (legend) { legendVertex(); return; }
    vec2 uv=vec2((gl_VertexIndex<<1)&2, gl_VertexIndex&2);
    gl_Position=vec4(uv*2.-1.,0.,1.);
    projectRay(uv,ray);
}
