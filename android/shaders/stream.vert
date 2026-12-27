#version 450
layout(location=0) out vec3 ray;
// The first two vec4s of Push. The fullscreen triangle has constant clip W.
layout(push_constant) uniform View {
    vec4 fov;
    vec4 rotation;
};
void projectRay(vec2 uv,out vec3 ray) {
    vec3 d=vec3(mix(fov.x,fov.y,uv.x),mix(fov.z,fov.w,uv.y),-1.);
    vec3 t=2.*cross(rotation.xyz,d);
    ray=d+(rotation.w*t+cross(rotation.xyz,t));
}
void main() {
    vec2 uv=vec2((gl_VertexIndex<<1)&2, gl_VertexIndex&2);
    gl_Position=vec4(uv*2.-1.,0.,1.);
    projectRay(uv,ray);
}
