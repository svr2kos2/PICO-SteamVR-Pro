cbuffer Object : register(b0) { float4 c[34]; }
float4 main(float4 pos:SV_Position,float4 src:TEXCOORD0) : SV_Target {
    float3 u=float3(c[0].x,c[1].x,c[2].x);
    float3 v=float3(c[0].y,c[1].y,c[2].y);
    float3 n=float3(c[0].z,c[1].z,c[2].z);
    float3 center=float3(c[0].w,c[1].w,c[2].w);
    // Six unit faces in SteamVR order. Only translations vary with the eye.
    bool side=all(v==float3(0,1,0)) && u.y==0 && (abs(u.x)==1 && u.z==0 || abs(u.z)==1 && u.x==0);
    bool cap=all(u==float3(1,0,0)) && all(v.xy==0) && abs(v.z)==1;
    bool sky=(side || cap) && all(cross(u,v)==n) && all(c[3]==float4(0,0,0,1))
        && all(abs(center+n*0.5-c[28].xyz)<0.0001) && c[28].w==1
        && (all(c[26]==float4(0,0,1,1)) || all(c[26]==float4(0,1,1,0)))
        && c[32].x==0 && c[33].x==0;
    [branch] if (sky && src.w>=0.99999) {
        uint2 p=uint2(pos.xy);
        uint3 tag=uint3(p.x,p.y,1^(p.x>>1)^(p.y>>1)^p.x^p.y)&1;
        float3 a=saturate(src.rgb);
        float3 srgb=a<=.0031308 ? a*12.92 : 1.055*pow(a,1/2.4)-.055;
        uint3 code=(uint3(round(srgb*255)) & 254) | tag;
        float3 v8=float3(code)/255;
        src.rgb=v8<=.04045 ? v8/12.92 : pow((v8+.055)/1.055,2.4);
    }
    return src;
}
