#include "preview_scene.hpp"

namespace {
// The OBJ mesh uses normals in attribute 1. Generated markers use RGB in the same slot.
struct Vertex { XrVector3f p,val; XrVector2f uv; };
static_assert(sizeof(Vertex)==8*sizeof(float));
using Mesh=std::vector<Vertex>;

constexpr char vertexShader[]=R"(#version 300 es
layout(location=0) in vec3 vertex;
layout(location=1) in vec3 attribute1;
layout(location=2) in vec2 textureCoord;
uniform vec4 rotation, frustum;
uniform vec3 position;
uniform float scale;
uniform int mode;
out vec3 value, point;
out vec2 uv;
vec3 rotate(vec3 p) {
    return p + 2.0 * cross(rotation.xyz, cross(rotation.xyz, p) + rotation.w*p);
}
void main() {
    point = position + rotate(vertex * scale);
    value = mode == 1 ? rotate(attribute1) : attribute1;
    uv = textureCoord;
    // Asymmetric per-eye OpenGL frustum, infinite far plane and 25 mm near plane.
    gl_Position = vec4(point.xy * frustum.xy + point.z * frustum.zw, -point.z - 0.05, -point.z);
})";

constexpr char fragmentShader[]=R"(#version 300 es
precision highp float;
precision highp int;
in vec3 value, point;
in vec2 uv;
uniform int mode;
uniform bool srgb;
uniform vec3 light;
uniform sampler2D image;
out vec4 color;
void main() {
    color = vec4(value,1.0);
    if (mode == 1) {
        vec3 n = normalize(value), v = normalize(-point);
        vec3 base = texture(image,uv).rgb;
        float diffuse = max(dot(n,light),0.0);
        float gloss = pow(max(dot(reflect(-light,n),v),0.0),36.0);
        float rim = pow(1.0-clamp(dot(n,v),0.0,1.0),3.0);
        color.rgb = base * (0.82 + 0.65*diffuse) + vec3(0.54,0.78,1.0)*(0.30*rim + 0.35*gloss);
    } else if (mode == 2) {
        color = texture(image,uv);
        if (color.a < 0.01) discard;
    }
    if (srgb) color.rgb = pow(color.rgb, vec3(2.2));
})";

void attach(GLuint program,GLenum kind,const char* source) {
    const GLuint shader=glCreateShader(kind);
    glShaderSource(shader,1,&source,nullptr);
    glCompileShader(shader);
    GLint ok=0;
    glGetShaderiv(shader,GL_COMPILE_STATUS,&ok);
    if (!ok) {
        char log[512]{};
        glGetShaderInfoLog(shader,sizeof(log),nullptr,log);
        WARN("Preview shader: %s",log);
    } else glAttachShader(program,shader);
    glDeleteShader(shader);
    require(ok,"Preview shader failed");
}

// Revolve a piecewise linear profile around a local axis. Solid geometry stays visible
// at oblique viewing angles and avoids implementation-dependent line-width limits.
struct Section { float along,radius; };
void revolve(Mesh& mesh,int axis,XrVector3f origin,XrVector3f rgb,
             std::initializer_list<Section> profile,int segments=16) {
    auto vertex=[&](Section s,int i) {
        const float t=6.2831853f*i/segments;
        const float a=s.radius*std::cos(t),b=s.radius*std::sin(t);
        auto p=axis==0 ? XrVector3f{s.along,a,b} :
               axis==1 ? XrVector3f{b,s.along,a} : XrVector3f{a,b,s.along};
        return Vertex{{p.x+origin.x,p.y+origin.y,p.z+origin.z},rgb,{}};
    };
    for (auto it=profile.begin()+1;it!=profile.end();++it) {
        for (int i=0;i<segments;++i) {
            auto a=vertex(it[-1],i), b=vertex(it[-1],i+1);
            auto c=vertex(*it,i), d=vertex(*it,i+1);
            mesh.insert(mesh.end(),{a,b,c,b,d,c});
        }
    }
}
void ring(Mesh& mesh,XrVector3f center,float radius,XrVector3f color) {
    revolve(mesh,1,center,color,{{0,radius-.003f},{.0025f,radius},
            {0,radius+.003f},{-.0025f,radius},{0,radius-.003f}},48);
}
void anchorGeometry(Mesh& mesh) {
    ring(mesh,{},.059f,{1,.79f,.35f});
    constexpr XrVector3f colors[]={{1,.25f,.27f},{.18f,1,.54f},{.24f,.59f,1}};
    for (int i=0;i<3;++i) {
        revolve(mesh,i,{},colors[i],{{0,.003f},{.090f,.003f},{.090f,.009f},{.114f,0}});
    }
    revolve(mesh,1,{},{1,1,1},{{-.013f,0},{0,.013f},{.013f,0}},8);
}
void stationGeometry(Mesh& mesh) {
    constexpr XrVector3f cyan{.27f,.91f,1};
    constexpr XrVector3f foot{0,-.039f,0};
    ring(mesh,foot,.070f,cyan);
    // SteamVR's curved glass front faces local -Z. Keep the arrow below the housing.
    revolve(mesh,2,foot,cyan,{{-.070f,.003f},{-.146f,.003f},{-.146f,.011f},{-.178f,0}});
}

void texture(GLuint id) {
    glBindTexture(GL_TEXTURE_2D,id);
    glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_WRAP_S,GL_CLAMP_TO_EDGE);
    glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_WRAP_T,GL_CLAMP_TO_EDGE);
    glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_MIN_FILTER,GL_LINEAR_MIPMAP_LINEAR);
    glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_MAG_FILTER,GL_LINEAR);
}
}

void PreviewScene::init(JNIEnv* env,jobject activity,const std::vector<XrPosef>& poses,
                        const std::vector<std::string>& serials) {
    require(poses.size()==serials.size() && poses.size()<=128,"Invalid station count");
    stations=poses;
    program=glCreateProgram();
    attach(program,GL_VERTEX_SHADER,vertexShader);
    attach(program,GL_FRAGMENT_SHADER,fragmentShader);
    glLinkProgram(program);
    GLint ok=0;
    glGetProgramiv(program,GL_LINK_STATUS,&ok);
    require(ok,"Linking preview shader");
    rotation=glGetUniformLocation(program,"rotation");
    position=glGetUniformLocation(program,"position");
    frustum=glGetUniformLocation(program,"frustum");
    mode=glGetUniformLocation(program,"mode");
    scale=glGetUniformLocation(program,"scale");
    light=glGetUniformLocation(program,"light");
    srgb=glGetUniformLocation(program,"srgb");

    Mesh mesh;
    auto end=[&](){return static_cast<GLint>(mesh.size());};
    glActiveTexture(GL_TEXTURE0);
    auto helper=env->FindClass("moe/svr/psvrp/headset/PreviewTextures");
    require(helper,"Preview texture helper");
    if (!stations.empty()) {
        auto load=env->GetStaticMethodID(helper,"station","(Landroid/content/Context;)[B");
        require(load,"Station mesh method");
        glGenTextures(1,&diffuse);
        texture(diffuse);
        auto bytes=static_cast<jbyteArray>(env->CallStaticObjectMethod(helper,load,activity));
        require(!env->ExceptionCheck(),"Loading station mesh");
        if (bytes) {
            const int n=env->GetArrayLength(bytes);
            require(n>0 && n%(3*sizeof(Vertex))==0,"Invalid station mesh");
            mesh.resize(n/sizeof(Vertex));
            env->GetByteArrayRegion(bytes,0,n,reinterpret_cast<jbyte*>(mesh.data()));
            env->DeleteLocalRef(bytes);
            model={0,end()};
            INFO("Anchor preview model triangles=%d stations=%zu",model.count/3,stations.size());
            glGenerateMipmap(GL_TEXTURE_2D);
        } else WARN("No SteamVR model in APK, showing station markers");
        marker.first=end();
        stationGeometry(mesh);
        marker.count=end()-marker.first;
    }
    anchor.first=end();
    anchorGeometry(mesh);
    anchor.count=end()-anchor.first;
    const Vertex a{{-2.4f,.5f,0},{},{0,0}}, b{{2.4f,.5f,0},{},{1,0}};
    const Vertex c{{-2.4f,-.5f,0},{},{0,1}}, d{{2.4f,-.5f,0},{},{1,1}};
    label={end(),6};
    mesh.insert(mesh.end(),{a,b,c,c,b,d});
    auto text=env->GetStaticMethodID(helper,"label","(Landroid/content/Context;ILjava/lang/String;)V");
    require(text,"Station label method");
    tags.resize(stations.size()+1);
    objects.resize(tags.size());
    labels.resize(tags.size());
    glGenTextures(tags.size(),tags.data());
    for (size_t i=0;i<tags.size();++i) {
        texture(tags[i]);
        auto serial=env->NewStringUTF(i ? serials[i-1].c_str() : "");
        require(serial,"Station serial");
        env->CallStaticVoidMethod(helper,text,activity,jint(i),serial);
        env->DeleteLocalRef(serial);
        require(!env->ExceptionCheck(),"Rendering preview label");
        glGenerateMipmap(GL_TEXTURE_2D);
    }
    env->DeleteLocalRef(helper);
    glBindTexture(GL_TEXTURE_2D,0);

    glGenVertexArrays(1,&vao);
    glBindVertexArray(vao);
    glGenBuffers(1,&vbo);
    glBindBuffer(GL_ARRAY_BUFFER,vbo);
    glBufferData(GL_ARRAY_BUFFER,mesh.size()*sizeof(Vertex),mesh.data(),GL_STATIC_DRAW);
    for (int i=0;i<3;++i) {
        glEnableVertexAttribArray(i);
        glVertexAttribPointer(i,i==2 ? 2:3,GL_FLOAT,GL_FALSE,sizeof(Vertex),
                              reinterpret_cast<const void*>(i*sizeof(XrVector3f)));
    }
    glBindVertexArray(0);
    glBindBuffer(GL_ARRAY_BUFFER,0);
    require(glGetError()==GL_NO_ERROR,"Preparing preview geometry");
}

void PreviewScene::render(Batch batch,const XrPosef& pose,int material,float size) const {
    const auto& q=pose.orientation;
    const auto& p=pose.position;
    glUniform4f(rotation,q.x,q.y,q.z,q.w);
    glUniform3f(position,p.x,p.y,p.z);
    glUniform1i(mode,material);
    glUniform1f(scale,size);
    glDrawArrays(GL_TRIANGLES,batch.first,batch.count);
}

void PreviewScene::prepare(const XrPosef& worldFromAnchor,XrVector3f head) {
    objects[0]=worldFromAnchor;
    for (size_t i=0;i<stations.size();++i) objects[i+1]=previewCompose(worldFromAnchor,stations[i]);
    for (size_t i=0;i<objects.size();++i)
        labels[i]=previewLabel(objects[i].position,head,i ? .088f : .144f);
}

void PreviewScene::draw(const XrView& eye) {
    glEnable(GL_DEPTH_TEST);
    glDepthFunc(GL_LESS);
    glDepthMask(GL_TRUE);
    glDisable(GL_CULL_FACE);
    glDisable(GL_BLEND);
    glActiveTexture(GL_TEXTURE0);
    glBindVertexArray(vao);
    glUseProgram(program);
    if (!encoding) glGetFramebufferAttachmentParameteriv(GL_DRAW_FRAMEBUFFER,GL_COLOR_ATTACHMENT0,
        GL_FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING,&encoding);
    glUniform1i(srgb,encoding==GL_SRGB);
    const auto& f=eye.fov;
    float l=tanf(f.angleLeft), r=tanf(f.angleRight), u=tanf(f.angleUp), d=tanf(f.angleDown);
    glUniform4f(frustum,2/(r-l),2/(u-d),(r+l)/(r-l),(u+d)/(u-d));
    const auto eyeFromWorld=previewEyeFromWorld(eye.pose);
    const auto sun=rotate(eyeFromWorld.orientation,{-.36f,.8f,.48f});
    glUniform3f(light,sun.x,sun.y,sun.z);
    render(anchor,previewCompose(eyeFromWorld,objects[0]));
    if (model.count) glBindTexture(GL_TEXTURE_2D,diffuse);
    for (size_t i=1;i<objects.size();++i) {
        const auto pose=previewCompose(eyeFromWorld,objects[i]);
        if (model.count) render(model,pose,1);
        render(marker,pose);
    }
    glEnable(GL_BLEND);
    glBlendFunc(GL_ONE,GL_ONE_MINUS_SRC_ALPHA);
    for (size_t i=0;i<tags.size();++i) {
        glBindTexture(GL_TEXTURE_2D,tags[i]);
        render(label,previewCompose(eyeFromWorld,labels[i].pose),2,labels[i].height);
    }
    glDisable(GL_BLEND);
    glBindTexture(GL_TEXTURE_2D,0);
    glBindVertexArray(0);
    glUseProgram(0);
}

PreviewScene::~PreviewScene() {
    if (program) glDeleteProgram(program);
    if (vao) glDeleteVertexArrays(1,&vao);
    if (vbo) glDeleteBuffers(1,&vbo);
    if (diffuse) glDeleteTextures(1,&diffuse);
    if (!tags.empty()) glDeleteTextures(tags.size(),tags.data());
}
