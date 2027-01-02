float4 main(float4 pos:SV_Position, float a:TEXCOORD0) : SV_Target {
    uint2 p=uint2(pos.xy);
    bool samplePoint=all((p&1)==((p.yx>>1)&1));
    return samplePoint?0:saturate(a*(4.0/3.0));
}
