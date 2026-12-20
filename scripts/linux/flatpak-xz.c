#include <lzma.h>

lzma_ret lzma_easy_encoder(lzma_stream *stream, uint32_t preset, lzma_check check) {
    const lzma_mt options = {
        .threads = 4,
        .preset = preset == 8 ? 3 : preset,
        .check = check,
    };
    return lzma_stream_encoder_mt(stream, &options);
}
