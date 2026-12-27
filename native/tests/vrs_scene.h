#pragma once

#include <d3d11.h>
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <stdexcept>

#pragma comment(lib,"d3dcompiler.lib")

namespace vrs {

// A binocular test chart at infinity. Both eyes share the same tangent-space
// pattern, even when their texture bounds and optical centres differ.
class Scene {
    Microsoft::WRL::ComPtr<ID3D11VertexShader> vs;
    Microsoft::WRL::ComPtr<ID3D11PixelShader> ps;
    Microsoft::WRL::ComPtr<ID3D11Buffer> cb;
    D3D11_VIEWPORT viewport{};

    struct Params {
        float left,top,spanX,spanY;
        float width,height,seconds,pad;
    };

    static void check(HRESULT hr,const char* what) {
        if (FAILED(hr)) throw std::runtime_error(what);
    }

public:
    void init(ID3D11Device* device,unsigned width,unsigned height) {
        viewport={0,0,float(width),float(height),0,1};
        static constexpr char shader[]=R"(
            cbuffer Chart {
                float2 origin, span;
                float2 extent;
                float seconds, pad;
            };
            struct Vertex { float4 pos:SV_Position; float2 uv:TEXCOORD0; };
            Vertex vertex(uint id:SV_VertexID) {
                Vertex v;
                // Clockwise in render-target coordinates (D3D11 default culling).
                v.uv=float2(id==1?2:0,id==2?2:0);
                v.pos=float4(v.uv*float2(2,-2)+float2(-1,1),0,1);
                return v;
            }
            float4 pixel(Vertex v):SV_Target {
                float2 q=origin+span*v.uv;
                float2 stepUV=span/extent;
                float aa=max(stepUV.x,stepUV.y);

                // Layered contour lines add a continuous shading workload
                // between targets. The chart stays stationary during saccades.
                float2 p=q*4.0;
                float field=0;
                [unroll] for(int i=0;i<5;i++) {
                    p=mul(float2x2(1.46,-1.27,1.27,1.46),p)+.38*sin(p.yx)+.73;
                    field+=sin(p.x)*cos(p.y)*exp2(-float(i));
                }
                float contours=pow(.5+.5*cos(17*field),8);
                float3 rgb=float3(.055,.095,.14)+float3(.025,.065,.082)*contours;

                float2 cell=round(q/.44);
                float2 local=q-.44*cell;
                float r=length(local);
                float centre=1-saturate(dot(cell,cell));
                float3 accent=lerp(float3(.28,.81,.84),float3(1,.71,.31),centre);

                // Integrate a linear frequency ramp, capped below the 1x1
                // sampling limit. Identical targets let the eyes compare detail.
                float peak=min(820,.40/aa);
                float phase=6.2831853*peak*r*(.12+.44*r/.155);
                float rings=.51+.32*cos(phase);
                float3 chart=float3(.91,.96,1)*rings;
                chart*=smoothstep(.021,.026,r);
                rgb=lerp(rgb,chart,1-smoothstep(.152,.156,r));
                float rim=1-smoothstep(.001,.001+aa,abs(r-.168));
                float dotMask=1-smoothstep(.008,.008+aa,r);
                float tick=1-smoothstep(.001,.001+aa,min(abs(local.x),abs(local.y)));
                tick*=smoothstep(.173,.175,r)*(1-smoothstep(.186,.188,r));
                // Only the small clock mark moves, outside the measured rings.
                float2 clock=.195*float2(sin(seconds*.55),-cos(seconds*.55));
                float mark=centre*(1-smoothstep(.005,.005+aa,length(local-clock)));
                return float4(lerp(rgb,accent,saturate(rim+dotMask+tick+mark)),1);
            }
        )";
        auto compile=[](const char* entry,const char* profile) {
            Microsoft::WRL::ComPtr<ID3DBlob> code,errors;
            HRESULT hr=D3DCompile(shader,sizeof(shader)-1,"vrs_scene",nullptr,nullptr,entry,profile,
                                  D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,&errors);
            check(hr,errors ? static_cast<const char*>(errors->GetBufferPointer()) : "Compile VRS chart");
            return code;
        };
        auto v=compile("vertex","vs_5_0"),p=compile("pixel","ps_5_0");
        check(device->CreateVertexShader(v->GetBufferPointer(),v->GetBufferSize(),nullptr,&vs),"VRS chart VS");
        check(device->CreatePixelShader(p->GetBufferPointer(),p->GetBufferSize(),nullptr,&ps),"VRS chart PS");
        D3D11_BUFFER_DESC desc{};
        desc.ByteWidth=sizeof(Params);
        desc.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        check(device->CreateBuffer(&desc,nullptr,&cb),"VRS chart parameters");
    }

    void draw(ID3D11DeviceContext* ctx,ID3D11RenderTargetView* target,
              float left,float right,float top,float bottom,float seconds) {
        Params data{left,top,right-left,bottom-top,viewport.Width,viewport.Height,seconds,0};
        ctx->UpdateSubresource(cb.Get(),0,nullptr,&data,0,0);
        ctx->OMSetRenderTargets(1,&target,nullptr);
        ctx->RSSetViewports(1,&viewport);
        ctx->IASetInputLayout(nullptr);
        ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx->VSSetShader(vs.Get(),nullptr,0);
        ctx->PSSetShader(ps.Get(),nullptr,0);
        ctx->PSSetConstantBuffers(0,1,cb.GetAddressOf());
        ctx->Draw(3,0);
        ctx->OMSetRenderTargets(0,nullptr,nullptr);
    }
};

} // namespace vrs
