#pragma once

#include "focus.h"
#include "lab.h"
#include "geometry.h"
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
    // Submitted projection in the wide view and the separate unsnapped
    // encoder target for this display time.
    float detailUV[2][4]{},focusUV[2][2]{};
    Focus frameFocus{};
    bool quad{};
    bool appProjection{};
    bool systemOnly{}; // A standalone SteamVR layer, with no game underneath.

    Focus renderedFocus(const aadt_profile::Profile& tier) const noexcept {
        auto result=frameFocus;
        if (tier.valid()) for (int e=0;e<2;++e)
            result.eye[e]={tier.snap(focusUV[e][0]),tier.snap(focusUV[e][1])};
        return result;
    }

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
        float inner, outer;
        unsigned systemOnly;
        float origin[2], encodedTexel[2];
        float sourceExtent[2], reserved[2];
        float detailRect[4],detailUV[4];
    };
    static_assert(sizeof(Parameters)==80*maxLayers+80);
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11VertexShader> vs;
    ComPtr<ID3D11PixelShader> ps[3], quadPs[3], bandPs[3];
    ComPtr<ID3D11SamplerState> sampler;
    ComPtr<ID3D11Buffer> cb;
    ComPtr<ID3D11Buffer> grid,indices;
    StereoProjection projection{};
    pvr1::VideoConfig video=pvr1::default_video;
    aadt_profile::Profile tier{};
    FocusHistory history{};

    // Resolve MSAA, make non-SRV inputs sampleable or build a mip chain
    // for AADT. Never retain a producer's texture.
    struct Scratch {
        ComPtr<ID3D11Texture2D> texture;
        ComPtr<ID3D11ShaderResourceView> srv;
    };
    Scratch scratch[2][maxLayers];

    // Generate mips separately for each wide view. Filtering the whole
    // four-view strip would also read the other eye and both insets.
    static bool wideBox(DirectUV& map,UINT width,UINT height,D3D11_BOX& box) {
        UINT start[2],end[2];
        for (int axis=0;axis<2;++axis) {
            const auto a=map.bounds[axis],b=a+map.bounds[axis+2];
            const auto length=axis?height:width;
            if (!(a>=0 && a<=1 && b>=0 && b<=1)) return false;
            start[axis]=UINT(std::round(std::min(a,b)*length));
            end[axis]=UINT(std::round(std::max(a,b)*length));
            if (end[axis]<=start[axis]) return false;
            map.bounds[axis]=b<a?1.f:0.f;
            map.bounds[axis+2]=b<a?-1.f:1.f;
            map.limit[axis]=.5f/(end[axis]-start[axis]);
            map.limit[axis+2]=1-map.limit[axis];
        }
        box={start[0],start[1],0,end[0],end[1],1};
        return true;
    }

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
                  D3D11_TEXTURE2D_DESC d, Scratch &temp, ComPtr<ID3D11ShaderResourceView> &srv,
                  bool mip=false,const D3D11_BOX* box=nullptr) {
        if (d.ArraySize!=1) return E_INVALIDARG;
        if (box) {
            if (!mip || d.SampleDesc.Count!=1) return E_INVALIDARG;
            d.Width=box->right-box->left;
            d.Height=box->bottom-box->top;
        }
        D3D11_SHADER_RESOURCE_VIEW_DESC view{};
        view.Format=viewFormat(d.Format);
        view.ViewDimension=D3D11_SRV_DIMENSION_TEXTURE2D;
        view.Texture2D.MipLevels=mip ? UINT(-1) : 1;
        if (!mip && d.SampleDesc.Count==1 && (d.BindFlags&D3D11_BIND_SHADER_RESOURCE)) {
            temp={};
            return device->CreateShaderResourceView(source,&view,&srv);
        }
        D3D11_TEXTURE2D_DESC old{};
        if (temp.texture) temp.texture->GetDesc(&old);
        if (!temp.srv || old.Width!=d.Width || old.Height!=d.Height || old.Format!=view.Format ||
            bool(old.MiscFlags&D3D11_RESOURCE_MISC_GENERATE_MIPS)!=mip) {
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
            if (mip) {
                // SteamVR's shared swap textures have only level zero.
                tmp.MipLevels=0;
                tmp.MiscFlags=D3D11_RESOURCE_MISC_GENERATE_MIPS;
                tmp.BindFlags|=D3D11_BIND_RENDER_TARGET;
            }
            HRESULT hr=device->CreateTexture2D(&tmp,nullptr,&temp.texture);
            if (FAILED(hr)) return hr;
            hr=device->CreateShaderResourceView(temp.texture.Get(),&view,&temp.srv);
            if (FAILED(hr)) return hr;
        }
        if (d.SampleDesc.Count>1)
            ctx->ResolveSubresource(temp.texture.Get(),0,source,0,view.Format);
        else
            ctx->CopySubresourceRegion(temp.texture.Get(),0,0,0,0,source,0,box);
        if (mip) ctx->GenerateMips(temp.srv.Get());
        srv=temp.srv;
        return S_OK;
    }

public:
    void selectProjection(const StereoProjection& next) noexcept {
        projection=next;
        history={};
    }

    // All VID4 variants share the shaders, grid topology and source scratch
    // textures. Called under DirectVideo's context lock, before taking gaze.
    void selectTier(const pvr1::VideoConfig& next) noexcept {
        if (next.render_width==video.render_width && next.input_flags==video.input_flags) return;
        video=next;
        tier=next.tier();
    }

    Focus snapshot(pvr1::Header& header,const Pose& pose,uint64_t epoch=0,
                   const DirectLayer* base=nullptr) {
        // Never move a submitted detail frustum, even on the first frame
        // after a tier switch. Enter ordinary stereo again with fresh history.
        if (base && base->quad) {
            history={};
            return base->renderedFocus(tier);
        }
        if (!video.dynamic() || !video.eyeTracking()) {
            history={};
            return {};
        }
        const auto margin=tier.valid() && !(base && base->systemOnly) ? lab::gazeMargin() : 0.f;
        return captureFocus(header,pose,projection,GetTickCount(),video.narrow(),tier,&history,margin,epoch);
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
        if (!config.valid() || (config.narrow() && enableQuad)) return E_INVALIDARG;
        if (!dev || (!optics.measured() && !(tanHalf>0 && std::isfinite(tanHalf)))) return E_INVALIDARG;
        *this=DirectComposite{};
        device=dev;
        video=config;
        tier=video.tier();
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
                uint count; float inner, outer; uint systemOnly;
                float2 origin, encodedTexel;
                float2 sourceExtent, reserved;
                #ifdef QUAD_DETAIL
                float4 detailRect, detailUV;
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
            #if AADT
            cbuffer Mesh : register(b1) { float4 axis[31]; };
            struct Vertex { float4 pos:SV_Position; float2 uv:TEXCOORD0; float2 t:TEXCOORD1; };
            Vertex vertex(uint id:SV_VertexID) {
                float4 x=axis[id%31], y=axis[id/31];
                Vertex o;
                o.pos=float4(x.x,y.y,0,1);
                o.uv=float2(x.z,y.z);
                o.t=float2(x.w,y.w);
                return o;
            }
            #else
            struct Vertex { float4 pos:SV_Position; float2 uv:TEXCOORD0; };
            Vertex vertex(uint id:SV_VertexID) {
                Vertex o;
                o.pos=float4(id==2?3:-1,id==1?3:-1,0,1);
                o.uv=o.pos.xy*float2(.5,-.5)+.5;
                return o;
            }
            #endif
            float2 texcoord(Map m,float2 q) {
                return clamp(m.bounds.xy+q*m.bounds.zw,m.limit.xy,m.limit.zw);
            }
            #if NARROW
            // Texels per unit eye UV. Solve the symmetric density integral
            // around the FRM9 centre. Both shoulders fit even at grid limits.
            float2 sourceUV(float2 packedUV, out float2 footprint) {
                float2 E=1/encodedTexel, K=float2(7680,7104), L=K/6;
                float2 halfBand=.5*(E-L)/(K-L), center=origin+.125;
                float2 u=(packedUV-.5)*E-L*(center-.5);
                float2 z=abs(u)-K*(halfBand-.015);
                float2 span=.015*(K+L);
                float2 slope=sqrt(lerp(K*K,L*L,saturate(z/span)));
                float2 x=halfBand-.015 + min(z,0)/K + 2*clamp(z,0,span)/(K+slope)
                         + max(z-span,0)/L;
                footprint=1/slope;
                return center+sign(u)*x;
            }
            #elif PACKED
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
                #ifdef COVERAGE
                // Never interpret game alpha as coverage. A standalone system
                // layer supplies its own alpha without darkening its RGB.
                float4 color=0;
                #if LAYERS==1
                [branch] if (systemOnly!=0)
                    color.a=saturate(image[0].SampleLevel(linearClamp,texcoord(map[0],uv),0).a);
                #endif
                #else
                float4 color;
                #if AADT
                // Interpolate the same 31x31 mesh the receiver uses. Select
                // mip levels with a smooth centre-to-periphery transition.
                float2 scale=lerp(inner,outer,smoothstep(.0625,.1875,abs(p.t-origin)));
                float2 du=float2(ddx(uv.x),ddy(uv.y));
                float2 dt=float2(ddx(p.t.x),ddy(p.t.y));
                float2 stepUV=du/max(dt,1e-8)/scale;
                float2 delta=stepUV*map[0].bounds.zw;
                #if LAYERS==1 && !defined(QUAD_DETAIL)
                // A compositor dashboard can replace a small quad base with
                // two full-resolution images. Filter directly, without
                // allocating two new mip chains on every focus transition.
                [branch] if (reserved.x>0) {
                    float2 d=min(stepUV*.25,.5*max(stepUV-1/sourceExtent,0));
                    float2 crossD=d*float2(1,-1);
                    color=.25*(image[0].SampleLevel(linearClamp,texcoord(map[0],uv-d),0)
                              +image[0].SampleLevel(linearClamp,texcoord(map[0],uv+d),0)
                              +image[0].SampleLevel(linearClamp,texcoord(map[0],uv-crossD),0)
                              +image[0].SampleLevel(linearClamp,texcoord(map[0],uv+crossD),0));
                } else
                #endif
                color=image[0].SampleGrad(linearClamp,texcoord(map[0],uv),float2(delta.x,0),float2(0,delta.y));
                #else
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
                #endif
                #if defined(QUAD_DETAIL) && PACKED
                // Both formats sample detail in eye UV. The encoder's
                // snapped origin may differ from the submitted projection.
                float2 offset=uv-detailUV.xy;
                float2 extent=detailUV.zw;
                #if AADT
                float2 footprint=abs(du);
                #endif
                float2 border=min(offset,extent-offset);
                [branch] if (reserved.x>0 && all(border>=0)) {
                    // The narrow view covers the exact crop in tangent space.
                    // Feather inward. Composite SteamVR overlays afterwards.
                    float2 q=offset/extent;
                    float2 width=footprint/extent;
                    float2 stepSize=min(width/3,.5*max(width-1/reserved,0));
                    float2 opposite=stepSize*float2(1,-1);
                    float3 detail;
                    [branch] if (any(stepSize*reserved>.001))
                        detail=.25*(detailAt(q+stepSize)+detailAt(q-stepSize)
                                   +detailAt(q+opposite)+detailAt(q-opposite));
                    else detail=detailAt(q);
                    float feather=min(.035,.25*min(extent.x,extent.y));
                    color.rgb=lerp(color.rgb,detail,smoothstep(0,feather,min(border.x,border.y)));
                }
                #endif
                color.a=1;
                #endif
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
                #ifdef COVERAGE
                // Neutral white is the normal encoder canvas. Do not apply
                // the sRGB transfer curve to the linear coverage signal.
                return float4((1-color.a).xxx,1);
                #else
                float3 c=saturate(color.rgb);
                float3 rgb=c<=.0031308 ? 12.92*c : 1.055*pow(c,1./2.4)-.055;
                #if AADT
                // In planar mode each tile carries one full-resolution component
                // in neutral grey. The 4:2:0 encoder can only subsample neutral UV.
                if (encodedTexel.x>=1.) {
                    float y=dot(rgb,float3(.2126,.7152,.0722));
                    float v=y;
                    if (encodedTexel.x==2.) v=.5+(rgb.b-y)/1.8556;
                    if (encodedTexel.x==3.) v=.5+(rgb.r-y)/1.5748;
                    return float4(v.xxx,1.);
                }
                #endif
                return float4(rgb,color.a);
                #endif
            }
        )";
        ComPtr<ID3DBlob> v;
        const D3D_SHADER_MACRO vsDefs[]={{"AADT",video.aadt()?"1":"0"},{nullptr,nullptr}};
        HRESULT hr=D3DCompile(shader,sizeof(shader)-1,nullptr,vsDefs,nullptr,"vertex","vs_5_0",0,0,&v,nullptr);
        if (FAILED(hr)) return hr;
        hr=dev->CreateVertexShader(v->GetBufferPointer(),v->GetBufferSize(),nullptr,&vs);
        if (FAILED(hr)) return hr;
        // Keep the common scene-only and scene+system paths branch-free
        // with respect to layer count, even on a 7680x3552 output surface.
        const char *variants[]={"1","2","16"};
        const bool downsample=video.render_width>video.video_width/2 || video.render_height>video.video_height;
        // Coverage only tracks system layers. It is independent of which
        // colour shader supplied the opaque game underneath.
        const bool band=video.aadt() && video.video_height!=video.video_width;
        for (int pass=0;pass<3;++pass) {
            if (pass==1 && (!enableQuad || !video.dynamic())) continue;
            if (pass==2 && !band) continue;
            auto& target=pass==2?bandPs:pass==1?quadPs:ps;
            for (int i=0;i<3;++i) {
                const D3D_SHADER_MACRO defs[]={
                    {"LAYERS",variants[i]},{"PACKED",video.dynamic()?"1":"0"},
                    {"NARROW",video.narrow()?"1":"0"},
                    {"AADT",video.aadt()?"1":"0"},
                    {"FILTER_SOURCE",(video.dynamic() || downsample)?"1":"0"},
                    {pass?(pass==2?"COVERAGE":"QUAD_DETAIL"):nullptr,pass?"1":nullptr},{nullptr,nullptr}};
                ComPtr<ID3DBlob> f;
                hr=D3DCompile(shader,sizeof(shader)-1,nullptr,defs,nullptr,"pixel","ps_5_0",0,0,&f,nullptr);
                if (FAILED(hr)) return hr;
                hr=dev->CreatePixelShader(f->GetBufferPointer(),f->GetBufferSize(),nullptr,&target[i]);
                if (FAILED(hr)) return hr;
            }
        }
        D3D11_SAMPLER_DESC s{};
        s.Filter=video.aadt()?D3D11_FILTER_MIN_MAG_MIP_LINEAR:D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT;
        s.MaxLOD=video.aadt()?D3D11_FLOAT32_MAX:0;
        s.AddressU=s.AddressV=s.AddressW=D3D11_TEXTURE_ADDRESS_CLAMP;
        s.ComparisonFunc=D3D11_COMPARISON_NEVER;
        s.MaxAnisotropy=1;
        hr=dev->CreateSamplerState(&s,&sampler);
        if (FAILED(hr)) return hr;
        D3D11_BUFFER_DESC d{};
        if (video.aadt()) {
            static constexpr auto mesh=aadt::triangles();
            D3D11_SUBRESOURCE_DATA data{mesh.data(),0,0};
            d.BindFlags=D3D11_BIND_INDEX_BUFFER;
            d.ByteWidth=sizeof(mesh);
            if (FAILED(hr=dev->CreateBuffer(&d,&data,&indices))) return hr;
            d.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
            d.ByteWidth=sizeof(aadt::Grid);
            if (FAILED(hr=dev->CreateBuffer(&d,nullptr,&grid))) return hr;
        }
        d.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        d.ByteWidth=quadPs[0]?sizeof(Parameters):offsetof(Parameters,detailRect);
        return dev->CreateBuffer(&d,nullptr,&cb);
    }

    enum class Band { Skip, White, Coverage };
    static Band selectBand(const std::vector<DirectLayer>& layers,bool requested,bool hasCoverage) {
        if (requested && (layers.size()>1 || (layers.size()==1 && layers.front().systemOnly)))
            return Band::Coverage;
        return hasCoverage ? Band::White : Band::Skip;
    }

    HRESULT draw(ID3D11DeviceContext *ctx,const std::vector<DirectLayer> &layers,ID3D11Texture2D *target,
                 const Focus& focus={},ID3D11Texture2D *right=nullptr,Band band=Band::Skip) {
        if (!ctx || !target || !cb || layers.empty() || layers.size()>maxLayers) return E_INVALIDARG;
        D3D11_TEXTURE2D_DESC out{};
        target->GetDesc(&out);
        if ((out.Width&1) || out.Format!=(video.tenBit()?DXGI_FORMAT_R10G10B10A2_UNORM:DXGI_FORMAT_R8G8B8A8_UNORM) ||
            out.SampleDesc.Count!=1 || out.ArraySize!=1) return E_INVALIDARG;
        if ((video.narrow() || video.aadt()) && (out.Width!=video.video_width || out.Height!=video.video_height))
            return E_INVALIDARG;
        ComPtr<ID3D11RenderTargetView> rtv[2];
        HRESULT hr=device->CreateRenderTargetView(target,nullptr,&rtv[0]);
        if (FAILED(hr)) return hr;
        if (video.aadt()) {
            if (!right || right==target || !focus.eye[0].validAadt(tier) || !focus.eye[1].validAadt(tier))
                return E_INVALIDARG;
            D3D11_TEXTURE2D_DESC other{};
            right->GetDesc(&other);
            if (other.Width!=out.Width || other.Height!=out.Height || other.Format!=out.Format ||
                other.SampleDesc.Count!=1 || other.ArraySize!=1) return E_INVALIDARG;
            if (FAILED(hr=device->CreateRenderTargetView(right,nullptr,&rtv[1]))) return hr;
        } else if (right) return E_INVALIDARG;
        const unsigned count=unsigned(layers.size());
        if (band!=Band::Skip && (!video.aadt() || out.Height==out.Width || !bandPs[0])) return E_INVALIDARG;
        const bool quad=layers.front().quad;
        const bool systemAtlas=video.aadt() && !quad && count==1 && layers.front().systemOnly;
        auto& shader=(quad?quadPs:ps)[std::min(count,3u)-1];
        if (!shader) return E_INVALIDARG;
        Parameters params[2]{};
        ComPtr<ID3D11ShaderResourceView> detail[2];
        ComPtr<ID3D11ShaderResourceView> views[2][maxLayers];
        for (int e=0;e<2;++e) {
            auto& p=params[e];
            p.count=count;
            // White uses the single-layer shader, even when switching scenes.
            p.systemOnly=band==Band::Coverage && count==1 && layers.front().systemOnly;
            if(systemAtlas)p.reserved[0]=1.f;
            if (video.aadt()) {
                // Colour pixels per unit of the fixed curve. Its central
                // slope is 3/2, so both tier families reconstruct 1:1 here.
                p.inner=2.f*tier.render/3.f;
                p.outer=p.inner*tier.outer/1000.f;
                p.origin[0]=aadt::gaze(tier,focus.eye[e].x);
                p.origin[1]=aadt::gaze(tier,focus.eye[e].y);
            } else {
                p.inner=video.inner_permille*.001f;
                p.outer=video.outer_permille*.001f;
                p.origin[0]=focus.eye[e].x/3840.f;
                p.origin[1]=focus.eye[e].y/3552.f;
            }
            p.encodedTexel[0]=video.planar()?1.f:2.f/out.Width;
            p.encodedTexel[1]=1.f/out.Height;
            for (unsigned i=0;i<count;++i) {
                const auto &layer=layers[i];
                auto *src=layer.color[e].Get();
                if (!src || src==target || src==right) return E_INVALIDARG;
                D3D11_TEXTURE2D_DESC d{};
                src->GetDesc(&d);
                auto &m=params[e].layer[i];
                m=mapping(layers.front(),layer,e,d.Width,d.Height);
                if (i==0) {
                    p.sourceExtent[0]=d.Width*std::abs(m.bounds[2]);
                    p.sourceExtent[1]=d.Height*std::abs(m.bounds[3]);
                }
                if (!(m.limit[0]<=m.limit[2] && m.limit[1]<=m.limit[3])) return E_INVALIDARG;
                const bool strip=video.aadt() && i==0 && quad && layer.color[0]==layer.color[1];
                if (strip) {
                    D3D11_BOX box{};
                    if (!wideBox(m,d.Width,d.Height,box)) return E_INVALIDARG;
                    hr=input(ctx,src,d,scratch[e][i],views[e][i],true,&box);
                    if (FAILED(hr)) return hr;
                } else if (e && src==layer.color[0].Get()) {
                    views[e][i]=views[0][i];
                    scratch[e][i]={};
                } else {
                    hr=input(ctx,src,d,scratch[e][i],views[e][i],video.aadt() && i==0 && !systemAtlas);
                    if (FAILED(hr)) return hr;
                }
            }
            for (unsigned i=count;i<maxLayers;++i) scratch[e][i]={};
            if(quad){
                auto* inset=layers.front().detail[e].Get();
                if(!inset || inset==target || inset==right)return E_INVALIDARG;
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
                if (video.aadt() || frame.appProjection) {
                    const auto& rect=frame.detailUV[e];
                    // An angularly shifted inset can straddle the wide edge.
                    // Clip in the shader, keeping the original texture scale.
                    for (int j=0;j<2;++j) {
                        const auto a=rect[j],s=rect[j+2];
                        if (frame.appProjection) {
                            if (!psvrp_quad::validAppAxis(a,s)) return E_INVALIDARG;
                        } else if (!(a>=0 && s>0 && a+s<=1.000001f)) return E_INVALIDARG;
                    }
                    std::copy_n(rect,4,p.detailUV);
                } else {
                    std::copy_n(p.origin,2,p.detailUV);
                    p.detailUV[2]=p.detailUV[3]=.25f;
                }
            }
        }
        // The encoder owns this context. Unbind the swap textures and target
        // before the keyed mutex is released and NVENC consumes the output.
        if (video.aadt()) {
            ctx->IASetIndexBuffer(indices.Get(),DXGI_FORMAT_R16_UINT,0);
            ctx->VSSetConstantBuffers(1,1,grid.GetAddressOf());
        } else ctx->OMSetRenderTargets(1,rtv[0].GetAddressOf(),nullptr);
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
            if (video.aadt()) {
                const aadt::Grid mesh(tier,focus.eye[e]);
                ctx->UpdateSubresource(grid.Get(),0,nullptr,&mesh,0,0);
                ctx->OMSetRenderTargets(1,rtv[e].GetAddressOf(),nullptr);
                D3D11_VIEWPORT viewport{0,0,float(tier.color),float(tier.color),0,1};
                for (unsigned tile=0;tile<(video.planar()?3u:1u);++tile) {
                    if (tile) {
                        params[e].encodedTexel[0]=float(tile+1);
                        ctx->UpdateSubresource(cb.Get(),0,nullptr,&params[e],0,0);
                        viewport.TopLeftX=float(tier.width*tile);
                    }
                    ctx->RSSetViewports(1,&viewport);
                    ctx->DrawIndexed(30*30*6,0,0);
                }
                if (band!=Band::Skip) {
                    const unsigned variant=band==Band::White ? 0u : std::min(count,3u)-1;
                    ctx->PSSetShader(bandPs[variant].Get(),nullptr,0);
                    const D3D11_VIEWPORT strip{0,float(tier.color),float(tier.color),float((tier.color+2)/3),0,1};
                    ctx->RSSetViewports(1,&strip);
                    ctx->DrawIndexed(30*30*6,0,0);
                    ctx->PSSetShader(shader.Get(),nullptr,0);
                }
            } else {
                D3D11_VIEWPORT viewport{e*out.Width*.5f,0,out.Width*.5f,float(out.Height),0,1};
                ctx->RSSetViewports(1,&viewport);
                ctx->Draw(3,0);
            }
        }
        ID3D11ShaderResourceView *nulls[maxLayers]{};
        ctx->PSSetShaderResources(0,count,nulls);
        if(quad) ctx->PSSetShaderResources(16,1,nulls);
        ctx->OMSetRenderTargets(0,nullptr,nullptr);
        return S_OK;
    }
};
} // namespace pvr
