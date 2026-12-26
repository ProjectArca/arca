#ifndef ARCA_UI_HOST_ABI_H
#define ARCA_UI_HOST_ABI_H

#include <stdint.h>

typedef struct ArcaQuad {
    float x;
    float y;
    float w;
    float h;
    float radius;
    uint32_t rgba;
} ArcaQuad;

typedef struct ArcaEvent {
    uint32_t kind;     // 0=none, 1=close, 2=mouse_down, 3=key_down
    float x;
    float y;
    uint32_t key_code;
} ArcaEvent;

int64_t arca_ui_open(const char *title, int64_t width, int64_t height);
int64_t arca_ui_begin_frame(int64_t handle, uint32_t clear_rgba);
int64_t arca_ui_push_quad(int64_t handle, float x, float y, float w, float h, float radius, uint32_t rgba);
int64_t arca_ui_end_frame(int64_t handle);
int64_t arca_ui_poll_event(int64_t handle);
void arca_ui_close(int64_t handle);

#endif
