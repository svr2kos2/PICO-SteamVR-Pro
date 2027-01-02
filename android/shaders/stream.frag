#version 450
layout(location=0) in vec3 ray;
layout(location=0) out vec4 color;
layout(binding=0) uniform sampler2D video;
layout(std430,binding=1) readonly buffer Mask { uint alphaBytes[]; };
layout(constant_id=3) const uint colorSide=1u;
layout(push_constant) uniform Params {
    vec4 fov;
    vec4 rotation;
    vec4 optics;     // accepted signed tangents L R U D
    vec4 packing;    // reference-grid origin and actual encoded eye dimensions
    vec4 crop;       // normalized decoder crop
    vec4 settings;   // path (VID4 brightness), eye index, inner (VID4 opacity), outer (VID4 has RG8 mask)
};

// FRM9 carries an optional 1920x888 SBS mask in packed AADT coordinates.
// R8 data is linear coverage. Bilerp within the current eye, including at edges.
float coverage(ivec2 p) {
    int i=p.y*1920+p.x+int(settings.y)*960;
    uint b=alphaBytes[i>>2]>>uint((i&3)*8);
    return float(b&255u)/255.;
}
float maskAlpha(vec2 pixel) {
    vec2 p=clamp(pixel*(vec2(960.,888.)/float(colorSide))-.5,vec2(0.),vec2(959.,887.));
    ivec2 a=ivec2(p), b=min(a+1,ivec2(959,887));
    vec2 w=fract(p);
    return mix(mix(coverage(a),coverage(ivec2(b.x,a.y)),w.x),
               mix(coverage(ivec2(a.x,b.y)),coverage(b),w.x),w.y);
}

void main() {
        // Keep each sample half a texel away from neighbouring atlas regions.
        float side=float(colorSide);
        vec2 pixel=clamp(ray.xy,vec2(.5),vec2(side-.5));
        // VID4 permits a landscape canvas only for the three-tile profiles.
        // Each neutral tile has a full-resolution component in its luma plane.
        vec2 src=crop.xy+(pixel/packing.zw)*crop.zw;
        vec3 c=texture(video,src).rgb;
        if (packing.z>packing.w) {
            vec2 stepX=vec2(crop.z/3.,0.);
            float cb=texture(video,src+stepX).g-.5;
            float cr=texture(video,src+2.*stepX).g-.5;
            c=c.g+vec3(1.5748*cr,-.187324*cb-.468124*cr,1.8556*cb);
        }
        c=clamp(c,0.,1.);
        vec3 linear=mix(pow((c+.055)/1.055,vec3(2.4)),c/12.92,lessThanEqual(c,vec3(.04045)));
#ifdef PSVRP_OPAQUE
        // Same YCbCr sample, texel guard and sRGB transfer on both pipelines.
        // The CPU admits only unity brightness and confirmed opaque coverage.
        color=vec4(linear,1.);
#else
        float alpha=settings.z;
        if (settings.w==1.) {
            alpha*=maskAlpha(pixel);
        } else if (packing.w!=packing.z && settings.w!=3.) {
            float rows=float((colorSide+2u)/3u);
            vec2 mask=vec2(pixel.x,side+clamp(pixel.y*(rows/side),.5,rows-.5));
            float band=clamp(texture(video,crop.xy+(mask/packing.zw)*crop.zw).r,0.,1.);
            if (settings.w==2.) {
                // The scene is already composited. Attenuate only the
                // uncovered fraction, clamping codec noise at both ends.
                float uncovered=band<.02 ? 0. : band>.98 ? 1. : band;
                alpha=mix(1.,alpha,uncovered);
            } else alpha*=band;
        }
        color=vec4(linear*(alpha*settings.x),alpha);
        return;
#endif
}
