#pragma once

#include "focus.h"
#include <d3d11.h>
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <algorithm>
#include <vector>
#pragma comment(lib,"d3dcompiler.lib")

namespace pvr {
using Microsoft::WRL::ComPtr;

struct DirectLayer {
    vr::IVRDriverDirectModeComponent::SubmitLayerPerEye_t eye[2]{};
    ComPtr<ID3D11Texture2D> color[2];
    ComPtr<ID3D11Texture2D> detail[2];
    uint32_t detailX[2]{},detailWidth{},detailHeight{};
    Focus frameFocus{};
    bool quad{};

    const vr::HmdMatrix34_t &head(int side) const {
        // Some producers supply the shared HMD transform only on the left.
        const auto &r=eye[side].mHmdPose.m[0];
        return eye[r[0]*r[0]+r[1]*r[1]+r[2]*r[2]>.5f ? side : 0].mHmdPose;
    }
};

// Eye UV -> layer eye UV in homogeneous coordinates, then texture bounds.
// The half-texel inset prevents bilinear filtering across an atlas seam.
struct DirectUV {
    float u[4],v[4],w[4],bounds[4],limit[4];
};

class DirectComposite {
    static constexpr unsigned maxLayers=16;
    struct Parameters {
        DirectUV layer[maxLayers];
        unsigned count;
        float inner, outer, pad;
        float origin[2], encodedTexel[2];
        float sourceExtent[2], reserved[2];
        float detailRect[4];
    };
    static_assert(sizeof(Parameters)==80*maxLayers+64);
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11VertexShader> vs;
    ComPtr<ID3D11PixelShader> ps[3], quadPs[3];
    ComPtr<ID3D11SamplerState> sampler;
    ComPtr<ID3D11Buffer> cb;
    StereoProjection projection{};
    pvr1::VideoConfig video=pvr1::default_video;

    // A normal SteamVR color set already supports sampling. Only MSAA or
    // non-SRV sets require scratch space. Never retain a producer's texture.
    struct Scratch {
        ComPtr<ID3D11Texture2D> texture;
        ComPtr<ID3D11ShaderResourceView> srv;
    };
    Scratch scratch[2][maxLayers];

    static DXGI_FORMAT viewFormat(DXGI_FORMAT f) {
        switch(f) {
        case DXGI_FORMAT_R8G8B8A8_TYPELESS: return DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
        case DXGI_FORMAT_B8G8R8A8_TYPELESS: return DXGI_FORMAT_B8G8R8A8_UNORM_SRGB;
        case DXGI_FORMAT_B8G8R8X8_TYPELESS: return DXGI_FORMAT_B8G8R8X8_UNORM_SRGB;
        case DXGI_FORMAT_R10G10B10A2_TYPELESS: return DXGI_FORMAT_R10G10B10A2_UNORM;
        case DXGI_FORMAT_R16G16B16A16_TYPELESS: return DXGI_FORMAT_R16G16B16A16_FLOAT;
        case DXGI_FORMAT_R32G32B32A32_TYPELESS: return DXGI_FORMAT_R32G32B32A32_FLOAT;
        default: return f;
        }
    }

    HRESULT input(ID3D11DeviceContext *ctx, ID3D11Texture2D *source,
                  D3D11_TEXTURE2D_DESC d, Scratch &temp, ComPtr<ID3D11ShaderResourceView> &srv) {
        if (d.ArraySize!=1) return E_INVALIDARG;
        D3D11_SHADER_RESOURCE_VIEW_DESC view{};
        view.Format=viewFormat(d.Format);
        view.ViewDimension=D3D11_SRV_DIMENSION_TEXTURE2D;
        view.Texture2D.MipLevels=1;
        if (d.SampleDesc.Count==1 && (d.BindFlags&D3D11_BIND_SHADER_RESOURCE)) {
            temp={};
            return device->CreateShaderResourceView(source,&view,&srv);
        }
        D3D11_TEXTURE2D_DESC old{};
        if (temp.texture) temp.texture->GetDesc(&old);
        if (!temp.srv || old.Width!=d.Width || old.Height!=d.Height || old.Format!=view.Format) {
            temp={};
            if (d.SampleDesc.Count>1) {
                UINT support=0;
                if (FAILED(device->CheckFormatSupport(view.Format,&support)) ||
                    !(support&D3D11_FORMAT_SUPPORT_MULTISAMPLE_RESOLVE)) return DXGI_ERROR_UNSUPPORTED;
            }
            D3D11_TEXTURE2D_DESC tmp{};
            tmp.Width=d.Width; tmp.Height=d.Height;
            tmp.MipLevels=tmp.ArraySize=tmp.SampleDesc.Count=1;
            tmp.Format=view.Format;
            tmp.BindFlags=D3D11_BIND_SHADER_RESOURCE;
            HRESULT hr=device->CreateTexture2D(&tmp,nullptr,&temp.texture);
            if (FAILED(hr)) return hr;
            hr=device->CreateShaderResourceView(temp.texture.Get(),&view,&temp.srv);
            if (FAILED(hr)) return hr;
        }
        if (d.SampleDesc.Count>1)
            ctx->ResolveSubresource(temp.texture.Get(),0,source,0,view.Format);
        else
            ctx->CopySubresourceRegion(temp.texture.Get(),0,0,0,0,source,0,nullptr);
        srv=temp.srv;
        return S_OK;
    }

public:
    Focus snapshot(pvr1::Header& header,const Pose& pose) const {
        return video.dynamic() && video.eyeTracking()
            ? captureFocus(header,pose,projection,GetTickCount()) : Focus{};
    }

    DirectUV mapping(const DirectLayer &first,const DirectLayer &layer,int eye,
                     unsigned inputWidth,unsigned inputHeight) const {
        const auto &b=layer.eye[eye].bounds;
        const auto &e=projection.eyes[eye];
        const float dx=.5f/inputWidth,dy=.5f/inputHeight;
        DirectUV m{{1,0,0},{0,1,0},{0,0,1},
                   {b.uMin,b.vMin,b.uMax-b.uMin,b.vMax-b.vMin},
                   {std::min(b.uMin,b.uMax)+dx,std::min(b.vMin,b.vMax)+dy,
                    std::max(b.uMin,b.uMax)-dx,std::max(b.vMin,b.vMax)-dy}};
        if (&first==&layer) return m;
        // Basis columns in tracking space. A ray is rotated into the
        // layer eye with (head_layer * eye)^T * (head_reference * eye).
        // Translation requires actual depth, never guess it from the IPD.
        const auto eyeToHead=e.eyeToHead();
        auto axis=[&](const vr::HmdMatrix34_t &head,int i,int j) {
            float v=0;
            for (int k=0;k<3;++k) v+=head.m[i][k]*eyeToHead.m[k][j];
            return v;
        };
        const auto &source=layer.head(eye), &reference=first.head(eye);
        float rot[3][3]{};
        for (int i=0;i<3;++i) for (int j=0;j<3;++j)
            for (int k=0;k<3;++k) rot[i][j]+=axis(source,k,i)*axis(reference,k,j);
        const float sx=e.right-e.left,sy=e.down-e.up;
        for (int j=0;j<3;++j) {
            // Coefficients of the rotated ray for (u,v,1), -Z forward.
            auto ray=[&](int i) {
                const auto *r=rot[i];
                return j==0 ? r[0]*sx : j==1 ? r[1]*sy : r[0]*e.left+r[1]*e.up-r[2];
            };
            m.w[j]=-ray(2);
            m.u[j]=(ray(0)-e.left*m.w[j])/sx;
            m.v[j]=(ray(1)-e.up*m.w[j])/sy;
        }
        return m;
    }

    HRESULT init(ID3D11Device *dev,const StereoProjection &optics,float tanHalf,
                 const pvr1::VideoConfig& config=pvr1::default_video,bool enableQuad=false) {
        if (!config.valid()) return E_INVALIDARG;
        if (!dev || (!optics.measured() && !(tanHalf>0 && std::isfinite(tanHalf)))) return E_INVALIDARG;
        *this=DirectComposite{};
        device=dev;
        video=config;
        for (int i=0;i<2;++i) {
            if (optics.measured() && !optics.eyes[i].valid()) return E_INVALIDARG;
            projection.eyes[i]=optics.measured() ? optics.eyes[i] :
                EyeProjection{-tanHalf,tanHalf,tanHalf,-tanHalf,0,0,0,0,0,0,1};
        }
        // A single pass avoids a second full-size stereo surface. Typed
        // sRGB SRVs decode before filtering, UNORM / float inputs are linear.
        // The encoder takes opaque, sRGB-encoded RGB.
        static const char shader[]=R"(
            #ifndef LAYERS
            #define LAYERS 1
            #endif
            struct Map { float4 u,v,w,bounds,limit; };
            cbuffer Params {
                Map map[16];
                uint count; float inner, outer, pad;
                float2 origin, encodedTexel;
                float2 sourceExtent, reserved;
                #ifdef QUAD_DETAIL
                float4 detailRect;
                #endif
            };
            Texture2D<float4> image[LAYERS]:register(t0);
            #ifdef QUAD_DETAIL
            Texture2D<float4> detailImage:register(t16);
            #endif
            SamplerState linearClamp:register(s0);
            #ifdef QUAD_DETAIL
            float3 detailAt(float2 q) {
                // Clamp every tap inside this subimage, including the seam
                // between the left and right inset in a single wide texture.
                float2 px=clamp(q*reserved,.5,reserved-.5);
                return detailImage.SampleLevel(linearClamp,(detailRect.xy+px)*detailRect.zw,0).rgb;
            }
            #endif
            struct Vertex { float4 pos:SV_Position; float2 uv:TEXCOORD0; };
            Vertex vertex(uint id:SV_VertexID) {
                Vertex o;
                o.pos=float4(id==2?3:-1,id==1?3:-1,0,1);
                o.uv=o.pos.xy*float2(.5,-.5)+.5;
                return o;
            }
            float2 texcoord(Map m,float2 q) {
                return clamp(m.bounds.xy+q*m.bounds.zw,m.limit.xy,m.limit.zw);
            }
            #if PACKED
            // Invert the client's integrated density. Mirror each axis at the
            // centre of the high-resolution band so both edges share one solve.
            float2 sourceUV(float2 packedUV, out float2 footprint) {
                float density=.75*outer+.25*inner;
                float2 t=packedUV*density-outer*origin;
                float2 side=step(.125*inner,t);
                float2 edge=lerp(origin,.75-origin,side);
                float2 w=min(.035,edge);
                t=lerp(t,.25*inner-t,side);
                // The transition has integrated length w*(inner+outer).
                // 2*z/(outer+slope) is the stable root of the quadratic.
                // A band touching an image edge has w=0 and no transition.
                float2 z=t+outer*w;
                float2 span=(inner+outer)*w;
                float2 slope=sqrt(lerp(outer*outer,inner*inner,saturate(z/max(span,1e-8))));
                float2 x=edge-w + min(z,0)/outer + 2*clamp(z,0,span)/(outer+slope)
                            + max(z-span,0)/inner;
                footprint=encodedTexel*density/slope;
                return lerp(x,1-x,side);
            }
            #endif
            float4 pixel(Vertex p):SV_Target {
                float2 uv=p.uv;
                float4 color;
                #if FILTER_SOURCE
                float2 footprint=encodedTexel;
                #if PACKED
                uv=sourceUV(uv,footprint);
                #endif
                // Both foveation and supersampling can shrink the scene.
                // Keep each tap inside this eye's bounds, including flipped V.
                float2 delta=min(footprint/3,.5*max(footprint-1/sourceExtent,0));
                [branch] if (any(delta>0)) {
                    float2 crossDelta=delta*float2(1,-1);
                    color=.25*(image[0].SampleLevel(linearClamp,texcoord(map[0],uv-delta),0)
                              +image[0].SampleLevel(linearClamp,texcoord(map[0],uv+delta),0)
                              +image[0].SampleLevel(linearClamp,texcoord(map[0],uv-crossDelta),0)
                              +image[0].SampleLevel(linearClamp,texcoord(map[0],uv+crossDelta),0));
                } else
                #endif
                color=image[0].SampleLevel(linearClamp,texcoord(map[0],uv),0);
                #if defined(QUAD_DETAIL) && PACKED
                float2 offset=uv-origin;
                float2 border=min(offset,.25-offset);
                [branch] if (reserved.x>0 && all(border>=0)) {
                    // The narrow view covers the exact crop in tangent space.
                    // Feather inward. Composite SteamVR overlays afterwards.
                    float2 q=offset*4;
                    float2 width=footprint*4;
                    float2 stepSize=min(width/3,.5*max(width-1/reserved,0));
                    float2 opposite=stepSize*float2(1,-1);
                    float3 detail=.25*(detailAt(q+stepSize)+detailAt(q-stepSize)
                                      +detailAt(q+opposite)+detailAt(q-opposite));
                    color.rgb=lerp(color.rgb,detail,smoothstep(0,.035,min(border.x,border.y)));
                }
                #endif
                color.a=1;
                #if LAYERS>1
                float3 ray=float3(uv,1);
                [unroll] for (uint i=1;i<LAYERS;++i) {
                    [branch] if (LAYERS==2 || i<count) {
                        Map m=map[i];
                        float z=dot(m.w.xyz,ray);
                        float2 q=float2(dot(m.u.xyz,ray),dot(m.v.xyz,ray));
                        if (z>0 && all(q>=0) && all(q<=z)) {
                            float4 s=image[i].SampleLevel(linearClamp,texcoord(m,q/z),0);
                            float a=saturate(s.a);
                            color=float4(s.rgb*a,a)+(1-a)*color;
                        }
                    }
                }
                #endif
                float3 c=saturate(color.rgb);
                float3 rgb=c<=.0031308 ? 12.92*c : 1.055*pow(c,1./2.4)-.055;
                return float4(rgb,color.a);
            }
        )";
        ComPtr<ID3DBlob> v;
        HRESULT hr=D3DCompile(shader,sizeof(shader)-1,nullptr,nullptr,nullptr,"vertex","vs_5_0",0,0,&v,nullptr);
        if (FAILED(hr)) return hr;
        hr=dev->CreateVertexShader(v->GetBufferPointer(),v->GetBufferSize(),nullptr,&vs);
        if (FAILED(hr)) return hr;
        // Keep the common scene-only and scene+system paths branch-free
        // with respect to layer count, even on a 7680x3552 output surface.
        const char *variants[]={"1","2","16"};
        const bool downsample=video.render_width>video.video_width/2 || video.render_height>video.video_height;
        // The normal shaders are unchanged. Compile the extra variants only
        // in an opted-in session, then select them only on a four-view match.
        for (int pass=0;pass<(enableQuad && video.dynamic()?2:1);++pass) {
            auto& target=pass?quadPs:ps;
            for (int i=0;i<3;++i) {
                const D3D_SHADER_MACRO defs[]={
                    {"LAYERS",variants[i]},{"PACKED",video.dynamic()?"1":"0"},
                    {"FILTER_SOURCE",(video.dynamic() || downsample)?"1":"0"},
                    {pass?"QUAD_DETAIL":nullptr,pass?"1":nullptr},{nullptr,nullptr}};
                ComPtr<ID3DBlob> f;
                hr=D3DCompile(shader,sizeof(shader)-1,nullptr,defs,nullptr,"pixel","ps_5_0",0,0,&f,nullptr);
                if (FAILED(hr)) return hr;
                hr=dev->CreatePixelShader(f->GetBufferPointer(),f->GetBufferSize(),nullptr,&target[i]);
                if (FAILED(hr)) return hr;
            }
        }
        D3D11_SAMPLER_DESC s{};
        s.Filter=D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT;
        s.AddressU=s.AddressV=s.AddressW=D3D11_TEXTURE_ADDRESS_CLAMP;
        s.ComparisonFunc=D3D11_COMPARISON_NEVER;
        s.MaxAnisotropy=1;
        hr=dev->CreateSamplerState(&s,&sampler);
        if (FAILED(hr)) return hr;
        D3D11_BUFFER_DESC d{};
        d.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        d.ByteWidth=quadPs[0]?sizeof(Parameters):offsetof(Parameters,detailRect);
        return dev->CreateBuffer(&d,nullptr,&cb);
    }

    HRESULT draw(ID3D11DeviceContext *ctx,const std::vector<DirectLayer> &layers,ID3D11Texture2D *target,
                 const Focus& focus={}) {
        if (!ctx || !target || !cb || layers.empty() || layers.size()>maxLayers) return E_INVALIDARG;
        D3D11_TEXTURE2D_DESC out{};
        target->GetDesc(&out);
        if ((out.Width&1) || out.Format!=DXGI_FORMAT_R8G8B8A8_UNORM ||
            out.SampleDesc.Count!=1 || out.ArraySize!=1) return E_INVALIDARG;
        ComPtr<ID3D11RenderTargetView> rtv;
        HRESULT hr=device->CreateRenderTargetView(target,nullptr,&rtv);
        if (FAILED(hr)) return hr;
        const unsigned count=unsigned(layers.size());
        const bool quad=layers.front().quad;
        auto& shader=(quad?quadPs:ps)[std::min(count,3u)-1];
        if (!shader) return E_INVALIDARG;
        Parameters params[2]{};
        ComPtr<ID3D11ShaderResourceView> detail[2];
        ComPtr<ID3D11ShaderResourceView> views[2][maxLayers];
        for (int e=0;e<2;++e) {
            auto& p=params[e];
            p.count=count;
            p.inner=video.inner_permille*.001f;
            p.outer=video.outer_permille*.001f;
            p.origin[0]=focus.eye[e].x/3840.f;
            p.origin[1]=focus.eye[e].y/3552.f;
            p.encodedTexel[0]=2.f/out.Width;
            p.encodedTexel[1]=1.f/out.Height;
            for (unsigned i=0;i<count;++i) {
                const auto &layer=layers[i];
                auto *src=layer.color[e].Get();
                if (!src || src==target) return E_INVALIDARG;
                D3D11_TEXTURE2D_DESC d{};
                src->GetDesc(&d);
                auto &m=params[e].layer[i];
                m=mapping(layers.front(),layer,e,d.Width,d.Height);
                if (i==0) {
                    p.sourceExtent[0]=d.Width*std::abs(m.bounds[2]);
                    p.sourceExtent[1]=d.Height*std::abs(m.bounds[3]);
                }
                if (!(m.limit[0]<=m.limit[2] && m.limit[1]<=m.limit[3])) return E_INVALIDARG;
                if (e && src==layer.color[0].Get()) {
                    views[e][i]=views[0][i];
                    scratch[e][i]={};
                } else {
                    hr=input(ctx,src,d,scratch[e][i],views[e][i]);
                    if (FAILED(hr)) return hr;
                }
            }
            for (unsigned i=count;i<maxLayers;++i) scratch[e][i]={};
            if(quad){
                auto* inset=layers.front().detail[e].Get();
                if(!inset || inset==target)return E_INVALIDARG;
                D3D11_TEXTURE2D_DESC d{};
                inset->GetDesc(&d);
                Scratch spare;
                if(FAILED(hr=input(ctx,inset,d,spare,detail[e])))return hr;
                auto& frame=layers.front();
                if(!frame.detailWidth || !frame.detailHeight || frame.detailHeight>d.Height ||
                   frame.detailWidth>d.Width || frame.detailX[e]>d.Width-frame.detailWidth)return E_INVALIDARG;
                p.reserved[0]=float(frame.detailWidth);
                p.reserved[1]=float(frame.detailHeight);
                p.detailRect[0]=float(frame.detailX[e]);
                p.detailRect[2]=1.f/d.Width;
                p.detailRect[3]=1.f/d.Height;
            }
        }
        // The encoder owns this context. Unbind the swap textures and target
        // before the keyed mutex is released and NVENC consumes the output.
        ctx->OMSetRenderTargets(1,rtv.GetAddressOf(),nullptr);
        ctx->OMSetBlendState(nullptr,nullptr,~0u);
        ctx->RSSetState(nullptr);
        ctx->IASetInputLayout(nullptr);
        ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx->VSSetShader(vs.Get(),nullptr,0);
        ctx->PSSetShader(shader.Get(),nullptr,0);
        ctx->PSSetSamplers(0,1,sampler.GetAddressOf());
        ctx->PSSetConstantBuffers(0,1,cb.GetAddressOf());
        for (int e=0;e<2;++e) {
            ID3D11ShaderResourceView *srv[maxLayers]{};
            for (unsigned i=0;i<count;++i) srv[i]=views[e][i].Get();
            ctx->PSSetShaderResources(0,count,srv);
            if(quad) ctx->PSSetShaderResources(16,1,detail[e].GetAddressOf());
            ctx->UpdateSubresource(cb.Get(),0,nullptr,&params[e],0,0);
            D3D11_VIEWPORT viewport{e*out.Width*.5f,0,out.Width*.5f,float(out.Height),0,1};
            ctx->RSSetViewports(1,&viewport);
            ctx->Draw(3,0);
        }
        ID3D11ShaderResourceView *nulls[maxLayers]{};
        ctx->PSSetShaderResources(0,count,nulls);
        if(quad) ctx->PSSetShaderResources(16,1,nulls);
        ctx->OMSetRenderTargets(0,nullptr,nullptr);
        return S_OK;
    }
};
} // namespace pvr
