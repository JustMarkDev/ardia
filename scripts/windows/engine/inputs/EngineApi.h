#ifndef ARDIA_ENGINE_API_H_
#define ARDIA_ENGINE_API_H_

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#if defined(_WIN32) && (defined(_M_IX86) || defined(_M_X64) || defined(__i386__) || defined(__x86_64__))
#define ARDIA_CALL __cdecl
#else
#define ARDIA_CALL
#endif

#if defined(__cplusplus)
#define ARDIA_STATIC_ASSERT(condition, message) static_assert(condition, message)
#else
#define ARDIA_STATIC_ASSERT(condition, message) _Static_assert(condition, message)
#endif

#define ARDIA_ENGINE_API_VERSION 2
#define ARDIA_ENGINE_API_MIN_VERSION 1
#define ARDIA_ENGINE_API_V1_SIZE 40
#define ARDIA_APP_ABI_VERSION 2

#define ARDIA_ENGINE_OK 0
#define ARDIA_ENGINE_ERROR_UNSUPPORTED 1
#define ARDIA_ENGINE_ERROR_BAD_ARGUMENT 2
#define ARDIA_ENGINE_ERROR_WRONG_THREAD 3
#define ARDIA_ENGINE_ERROR_STOPPING 4

#define ARDIA_ENGINE_FD_READABLE 0x1u
#define ARDIA_ENGINE_FD_WRITABLE 0x2u

#define ARDIA_ENGINE_SURFACE_NONE 0u
#define ARDIA_ENGINE_SURFACE_WIN32 1u
#define ARDIA_ENGINE_SURFACE_X11 2u
#define ARDIA_ENGINE_SURFACE_WAYLAND 3u

#define ARDIA_ENGINE_WINDOW_SURFACE_V1_SIZE 32u

#define ARDIA_APP_START_OK 0

#define ARDIA_APP_ABI_VERSION_SYMBOL "ArdiaAppAbiVersion"
#define ARDIA_APP_START_SYMBOL "ArdiaAppStart"
#define ARDIA_APP_PRE_TRANSLATE_MESSAGE_SYMBOL "ArdiaAppPreTranslateMessage"
#define ARDIA_APP_STOP_SYMBOL "ArdiaAppStop"
#define ARDIA_APP_START_FAILURE_SYMBOL "ArdiaAppStartFailure"
#define ARDIA_APP_START_FAILURE_TEXT_SYMBOL "ArdiaAppStartFailureText"

#if defined(_WIN32)
#define ARDIA_APP_LIBRARY_NAME "ArdiaApp.dll"
#else
#define ARDIA_APP_LIBRARY_NAME "libardia_app.so"
#endif

typedef void (ARDIA_CALL *ArdiaEngineReply)(void *context, const char *json);
typedef void (ARDIA_CALL *ArdiaEngineEventSink)(void *context, const char *topic, const char *json);
typedef void (ARDIA_CALL *ArdiaEngineTask)(void *context);
typedef void (ARDIA_CALL *ArdiaEngineFdReady)(void *context, int32_t fd, uint32_t ready);
typedef void (ARDIA_CALL *ArdiaEngineAsk)(void *context, const char *questionJson, ArdiaEngineReply answer, void *answerContext);

typedef struct ArdiaEngineDisplay {
  uint32_t size;
  uint32_t kind;
  const char *name;
  void *nativeDisplay;
} ArdiaEngineDisplay;

typedef struct ArdiaEngineWindowSurface {
  uint32_t size;
  uint32_t kind;
  uint64_t windowHandle;
  void *nativeDisplay;
  void *nativeSurface;
  void *nativeShellSurface;
  void *nativeToplevel;
} ArdiaEngineWindowSurface;

typedef struct ArdiaEngineApi {
  uint32_t version;
  uint32_t size;
  void (ARDIA_CALL *setEventSink)(ArdiaEngineEventSink sink, void *context);
  void (ARDIA_CALL *hostCall)(const char *verb, const char *argsJson, uint64_t windowHandle, ArdiaEngineReply reply, void *context);
  void (ARDIA_CALL *engineCall)(const char *name, const char *profileDir, const char *argsJson, ArdiaEngineReply reply, void *context);
  const char *(ARDIA_CALL *testGateRefusal)(void);
  int32_t (ARDIA_CALL *postTask)(uint64_t delayMicroseconds, ArdiaEngineTask task, void *context);
  uint64_t (ARDIA_CALL *watchFd)(int32_t fd, uint32_t interest, ArdiaEngineFdReady ready, void *context);
  void (ARDIA_CALL *unwatchFd)(uint64_t watch);
  const ArdiaEngineDisplay *(ARDIA_CALL *display)(void);
  int32_t (ARDIA_CALL *attachWindow)(const ArdiaEngineWindowSurface *surface);
  void (ARDIA_CALL *detachWindow)(uint64_t windowHandle);
  void (ARDIA_CALL *setQuestionHandler)(ArdiaEngineAsk ask, void *context);
  void (ARDIA_CALL *setDisplayDispatch)(ArdiaEngineTask dispatch, void *context);
} ArdiaEngineApi;

typedef uint32_t (ARDIA_CALL *ArdiaAppAbiVersionFunction)(void);
typedef int32_t (ARDIA_CALL *ArdiaAppStartFunction)(const ArdiaEngineApi *engine);
typedef int32_t (ARDIA_CALL *ArdiaAppPreTranslateFunction)(const void *message);
typedef void (ARDIA_CALL *ArdiaAppStopFunction)(void);
typedef const char *(ARDIA_CALL *ArdiaAppStartFailureTextFunction)(void);
typedef int (ARDIA_CALL *ArdiaAppRunFunction)(void);
typedef const wchar_t *(ARDIA_CALL *ArdiaAppStartFailureFunction)(void);

ARDIA_STATIC_ASSERT(offsetof(ArdiaEngineApi, setEventSink) == 8, "the table starts with two 32-bit words");
ARDIA_STATIC_ASSERT(sizeof(uint64_t) == 8, "64-bit handles are 8 bytes");

#if UINTPTR_MAX == 0xFFFFFFFFFFFFFFFFu
ARDIA_STATIC_ASSERT(offsetof(ArdiaEngineApi, postTask) == ARDIA_ENGINE_API_V1_SIZE, "the v1 table is 40 bytes");
ARDIA_STATIC_ASSERT(offsetof(ArdiaEngineApi, setDisplayDispatch) == 96, "setDisplayDispatch is the last v2 field");
ARDIA_STATIC_ASSERT(sizeof(ArdiaEngineApi) == 104, "the v2 table is 104 bytes");
ARDIA_STATIC_ASSERT(sizeof(ArdiaEngineDisplay) == 24, "ArdiaEngineDisplay is 24 bytes");
ARDIA_STATIC_ASSERT(offsetof(ArdiaEngineDisplay, nativeDisplay) == 16, "nativeDisplay follows name");
ARDIA_STATIC_ASSERT(sizeof(ArdiaEngineWindowSurface) == 48, "ArdiaEngineWindowSurface is 48 bytes");
ARDIA_STATIC_ASSERT(offsetof(ArdiaEngineWindowSurface, windowHandle) == 8, "windowHandle follows kind");
ARDIA_STATIC_ASSERT(offsetof(ArdiaEngineWindowSurface, nativeSurface) == 24, "nativeSurface follows nativeDisplay");
ARDIA_STATIC_ASSERT(offsetof(ArdiaEngineWindowSurface, nativeShellSurface) == ARDIA_ENGINE_WINDOW_SURFACE_V1_SIZE, "the shell surface follows the v1 fields");
ARDIA_STATIC_ASSERT(offsetof(ArdiaEngineWindowSurface, nativeToplevel) == 40, "nativeToplevel is the last field");
#endif

#ifdef __cplusplus
}
#endif

#endif
