#pragma once

typedef struct Session FlexspeakSession;
typedef void (*FlexspeakCallback)(const char *json, void *context);

FlexspeakSession *flexspeak_connect(const char *address, const char *nickname, const char *password,
                                    unsigned long long channel, const char *channel_password,
                                    FlexspeakCallback callback, void *context);
void flexspeak_command(FlexspeakSession *session, const char *json);
void flexspeak_disconnect(FlexspeakSession *session);
void flexspeak_leave_all(void);
_Bool flexspeak_frame_peek(FlexspeakSession *session, unsigned long slot, unsigned int *width,
                           unsigned int *height, float *rotation);
_Bool flexspeak_frame_nv12(FlexspeakSession *session, unsigned long slot, unsigned int width,
                           unsigned int height, unsigned char *y, unsigned int y_stride,
                           unsigned long y_length, unsigned char *uv, unsigned int uv_stride,
                           unsigned long uv_length);
void flexspeak_push_screen(const unsigned char *y, unsigned long y_length, unsigned int y_stride,
                           const unsigned char *uv, unsigned long uv_length, unsigned int uv_stride,
                           unsigned int width, unsigned int height, unsigned int rotation);

// The Monster page: the collection, the account and the caffeine estimate (rust/src/collection.rs).
typedef struct Collection FlexspeakCollection;
FlexspeakCollection *flexspeak_collection_open(const char *server, FlexspeakCallback callback, void *context);
void flexspeak_collection_command(FlexspeakCollection *collection, const char *json);
