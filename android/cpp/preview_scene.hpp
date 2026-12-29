#pragma once
#include "common.hpp"
#include "preview_label.hpp"
#include <GLES3/gl3.h>

// Owned by the XR thread. Initialise and destroy while the preview context is current.
class PreviewScene {
    struct Batch { GLint first; GLsizei count; };
    Batch anchor{},marker{},model{},label{};
    GLuint program{},vao{},vbo{},diffuse{};
    GLint rotation{},position{},frustum{},mode{},scale{},light{},srgb{};
    GLint encoding=0;
    std::vector<GLuint> tags;
    std::vector<XrPosef> stations;
    std::vector<XrPosef> objects;
    std::vector<PreviewLabel> labels;
    void render(Batch batch,const XrPosef& pose,int material=0,float size=1.f) const;
public:
    PreviewScene()=default;
    PreviewScene(const PreviewScene&)=delete;
    PreviewScene& operator=(const PreviewScene&)=delete;
    void init(JNIEnv* env,jobject activity,const std::vector<XrPosef>& stations,
              const std::vector<std::string>& serials);
    void prepare(const XrPosef& worldFromAnchor,XrVector3f head);
    void draw(const XrView& eye);
    ~PreviewScene();
};
