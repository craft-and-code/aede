/* The existing approved libFLAC encoder; caller owns codec/container clocks and permission. */
#include "flac_encoder.h"
#include <FLAC/stream_encoder.h>
#include <stdlib.h>
#include <string.h>
typedef struct {
    FLAC__StreamEncoder *encoder;
    int32_t *packed;
    unsigned channels, bits;
    uint8_t streaminfo[34], header[42];
    size_t header_size;
    int have_streaminfo, finished;
    AedeFlacPacket packet;
    void *user;
} LiveEncoder;
static FLAC__StreamEncoderWriteStatus encoded(const FLAC__StreamEncoder *encoder,
    const FLAC__byte bytes[], size_t size, uint32_t samples, uint32_t frame, void *user) {
    LiveEncoder *state = user;
    (void)encoder; (void)frame;
    if (!samples) {
        size_t needed = sizeof(state->header) - state->header_size;
        size_t count = size < needed ? size : needed;
        memcpy(state->header + state->header_size, bytes, count); state->header_size += count;
        if (state->header_size == sizeof(state->header) && !state->have_streaminfo) {
            if (memcmp(state->header, "fLaC", 4) || (state->header[4] & 0x7f) != 0 ||
                state->header[5] != 0 || state->header[6] != 0 || state->header[7] != 34)
                return FLAC__STREAM_ENCODER_WRITE_STATUS_FATAL_ERROR;
            memcpy(state->streaminfo, state->header + 8, 34); state->have_streaminfo = 1;
        }
        return FLAC__STREAM_ENCODER_WRITE_STATUS_OK;
    }
    if (!state->packet || size > 256 * 1024 || !samples || samples > 4096 ||
        !state->packet(state->user, bytes, size, samples)) return FLAC__STREAM_ENCODER_WRITE_STATUS_FATAL_ERROR;
    return FLAC__STREAM_ENCODER_WRITE_STATUS_OK;
}
void *aede_flac_encoder_new(unsigned rate, unsigned channels, unsigned bits) {
    if (rate < 8000 || rate > 384000 || channels < 1 || channels > 8 || (bits != 24 && bits != 32)) return NULL;
    LiveEncoder *state = calloc(1, sizeof(*state)); if (!state) return NULL;
    state->channels = channels; state->bits = bits;
    state->packed = malloc(8192 * 8 * sizeof(int32_t)); state->encoder = FLAC__stream_encoder_new();
    if (!state->packed || !state->encoder ||
        !FLAC__stream_encoder_set_channels(state->encoder, channels) ||
        !FLAC__stream_encoder_set_bits_per_sample(state->encoder, bits) ||
        !FLAC__stream_encoder_set_sample_rate(state->encoder, rate) ||
        !FLAC__stream_encoder_set_compression_level(state->encoder, 4) ||
        !FLAC__stream_encoder_set_blocksize(state->encoder, 4096) ||
        !FLAC__stream_encoder_set_streamable_subset(state->encoder, false) ||
        FLAC__stream_encoder_init_stream(state->encoder, encoded, NULL, NULL, NULL, state) != FLAC__STREAM_ENCODER_INIT_STATUS_OK ||
        !state->have_streaminfo) { aede_flac_encoder_free(state); return NULL; }
    return state;
}
int aede_flac_encoder_streaminfo(void *opaque, uint8_t *target, size_t size) {
    LiveEncoder *state = opaque;
    if (!state || !target || size != 34 || !state->have_streaminfo) return 0;
    memcpy(target, state->streaminfo, 34); return 1;
}
int aede_flac_encoder_push(void *opaque, const int32_t *frames, size_t count, AedeFlacPacket packet, void *user) {
    LiveEncoder *state = opaque;
    if (!state || state->finished || !packet || count > 8192 || (count && !frames)) return 0;
    unsigned shift = 32 - state->bits;
    /* Refuse a precision mismatch before submitting ANY sample, instead of truncating low bits. */
    for (size_t f = 0; f < count; f++) for (unsigned c = 0; c < state->channels; c++) {
        int32_t word = frames[f * 8 + c];
        if (shift && ((uint32_t)word & ((1u << shift) - 1u))) return 0;
        state->packed[f * state->channels + c] = shift ? word / (int32_t)(1u << shift) : word;
    }
    state->packet = packet; state->user = user;
    int ok = FLAC__stream_encoder_process_interleaved(state->encoder, state->packed, (uint32_t)count);
    state->packet = NULL; state->user = NULL; return ok;
}
int aede_flac_encoder_finish(void *opaque, AedeFlacPacket packet, void *user) {
    LiveEncoder *state = opaque;
    if (!state || state->finished || !packet) return 0;
    state->finished = 1; state->packet = packet; state->user = user;
    int ok = FLAC__stream_encoder_finish(state->encoder);
    state->packet = NULL; state->user = NULL; return ok;
}
void aede_flac_encoder_free(void *opaque) {
    LiveEncoder *state = opaque; if (!state) return;
    /* delete releases an unfinished live stream without publishing trailing callbacks. */
    if (state->encoder) FLAC__stream_encoder_delete(state->encoder);
    free(state->packed); free(state);
}
