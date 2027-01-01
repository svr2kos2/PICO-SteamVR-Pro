#version 450
layout(location=0) in vec3 ray;
layout(location=0) out vec4 color;
layout(binding=0) uniform sampler2D video;
layout(std430,binding=1) readonly buffer Mask { uint alphaBytes[]; };
layout(constant_id=0) const bool narrowAtlas=false;
layout(constant_id=1) const bool legend=false;
layout(constant_id=3) const uint colorSide=1u;
layout(push_constant) uniform Params {
    vec4 fov;
    vec4 rotation;
    vec4 optics;     // accepted signed tangents L R U D
    vec4 packing;    // reference-grid origin and actual encoded eye dimensions
    vec4 crop;       // normalized decoder crop
    vec4 settings;   // path (VID4 brightness), eye index, inner (VID4 opacity), outer (VID4 has RG8 mask)
};

// The PC maps a packed texel back to a full-resolution ray. Here we need
// the forward integral of that density, with the same two smoothed edges.
vec2 ramp(vec2 t, vec2 w) {
    // A focus touching the edge has zero shoulder and reduces to max(t,0).
    vec2 shoulder=clamp(t+w,vec2(0.),2.*w);
    return max(t-w,vec2(0.)) + shoulder*shoulder/(4.*max(w,vec2(1e-8)));
}
// VID3 has a fixed central density and an exact 1/6 outer density.
// The 36-pixel FRM9 focus grid leaves room for both .015 shoulders.
const vec2 K=vec2(7680.,7104.);
const vec2 L=K/6.;
vec2 center() { return packing.xy/(.5*K)+.125; }
vec2 halfBand() { return .5*(packing.zw-L)/(K-L); }

vec2 packedUV(vec2 p) {
    if (narrowAtlas) {
        vec2 m=center(), r=halfBand();
        vec2 integrated=ramp(p-m+r,vec2(.015))-ramp(p-m-r,vec2(.015));
        return (L*p+(K-L)*integrated)/packing.zw;
    }
    // FRM9 origins stay on the reference grid for every negotiated scale.
    vec2 a=packing.xy/vec2(3840.,3552.);
    vec2 w1=min(vec2(.035),a);
    vec2 w2=min(vec2(.035),.75-a);
    float inner=settings.z, outer=settings.w;
    vec2 focus=ramp(p-a,w1)-ramp(p-a-.25,w2);
    return (outer*p+(inner-outer)*focus)/(.75*outer+.25*inner);
}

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
#ifndef PSVRP_OPAQUE
    if (legend)
#endif
    {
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
#ifndef PSVRP_OPAQUE
    bool detail=settings.x<0.;
    color=vec4(0.,0.,0.,detail?0.:1.);
    if (ray.z>=-.001) return;
    vec2 slope=ray.xy/(-ray.z);
    vec2 p=(slope-optics.xz)/(optics.yw-optics.xz);
    if (any(lessThan(p,vec2(0.))) || any(greaterThan(p,vec2(1.)))) return;
    // Keep the half-texel guard in decoder pixels even after PC supersampling.
    vec2 pixel=(settings.x>0.?p:packedUV(p))*packing.zw;
    vec2 src=clamp(pixel,vec2(.5),packing.zw-.5)/packing.zw;
    src.x=(settings.y+src.x)*.5;
    vec3 rgb=texture(video,crop.xy+src*crop.zw).rgb;
    vec3 c=clamp(rgb,0.,1.);
    vec3 linear=mix(pow((c+.055)/1.055,vec3(2.4)),c/12.92,lessThanEqual(c,vec3(.04045)));
    float alpha=1.;
    if (detail) {
        // Fade in source space, including the transparent corners of the
        // rotated footprint. Both layers sample exactly the same source ray.
        vec2 fade;
        if (narrowAtlas) {
            // Match narrowPlan.detail and leave two transparent pixels at each edge.
            vec2 edge=(.5*vec2(1592.,1472.)-2.)/(1.25*K);
            fade=1.-smoothstep(halfBand()-.015,edge,abs(p-center()));
        } else {
            vec2 rel=p-packing.xy/vec2(3840.,3552.);
            vec2 edge=min(rel,.25-rel);
            fade=smoothstep(vec2(0.),vec2(.035),edge);
        }
        alpha=fade.x*fade.y;
    }
    color=vec4(linear*alpha,alpha);
#endif
}
