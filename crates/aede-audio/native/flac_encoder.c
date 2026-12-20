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
static void final_streaminfo(const FLAC__StreamEncoder *encoder,
    const FLAC__StreamMetadata *metadata, void *user) {
    LiveEncoder *state = user;
    (void)encoder;
    if (metadata->type != FLAC__METADATA_TYPE_STREAMINFO) return;
    const FLAC__StreamMetadata_StreamInfo *info = &metadata->data.stream_info;
    uint8_t *out = state->streaminfo;
    out[0] = info->min_blocksize >> 8; out[1] = info->min_blocksize;
    out[2] = info->max_blocksize >> 8; out[3] = info->max_blocksize;
    out[4] = info->min_framesize >> 16; out[5] = info->min_framesize >> 8; out[6] = info->min_framesize;
    out[7] = info->max_framesize >> 16; out[8] = info->max_framesize >> 8; out[9] = info->max_framesize;
    /* A count outside the 36-bit STREAMINFO field is represented as unknown. */
    uint64_t total = info->total_samples < (UINT64_C(1) << 36) ? info->total_samples : 0;
    uint64_t packed = ((uint64_t)info->sample_rate << 44) | ((uint64_t)(info->channels - 1) << 41) |
        ((uint64_t)(info->bits_per_sample - 1) << 36) | total;
    for (unsigned i = 0; i < 8; i++) out[10 + i] = packed >> (56 - 8 * i);
    memcpy(out + 18, info->md5sum, sizeof(info->md5sum));
}
static void *new_encoder(unsigned rate, unsigned channels, unsigned bits,
    FLAC__StreamEncoderMetadataCallback metadata) {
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
        FLAC__stream_encoder_init_stream(state->encoder, encoded, NULL, NULL, metadata, state) != FLAC__STREAM_ENCODER_INIT_STATUS_OK ||
        !state->have_streaminfo) { aede_flac_encoder_free(state); return NULL; }
    return state;
}
void *aede_flac_encoder_new(unsigned rate, unsigned channels, unsigned bits) {
    if (rate < 8000 || rate > 384000 || channels < 1 || channels > 8 || (bits != 24 && bits != 32)) return NULL;
    return new_encoder(rate, channels, bits, NULL);
}
void *aede_flac_source_encoder_new(unsigned rate, unsigned channels, unsigned bits) {
    if (!FLAC__format_sample_rate_is_valid(rate) || channels < 1 || channels > 8 || bits < 4 || bits > 32) return NULL;
    return new_encoder(rate, channels, bits, final_streaminfo);
}
int aede_flac_encoder_streaminfo(void *opaque, uint8_t *target, size_t size) {
    LiveEncoder *state = opaque;
    if (!state || !target || size != 34 || !state->have_streaminfo) return 0;
    memcpy(target, state->streaminfo, 34); return 1;
}
static int push(LiveEncoder *state, const int32_t *frames, size_t count, unsigned stride, AedeFlacPacket packet, void *user) {
    if (!state || state->finished || !packet || count > 8192 || (count && !frames)) return 0;
    unsigned shift = 32 - state->bits;
    /* Refuse a precision mismatch before submitting ANY sample, instead of truncating low bits. */
    for (size_t f = 0; f < count; f++) for (unsigned c = 0; c < state->channels; c++) {
        int32_t word = frames[f * stride + c];
        if (shift && ((uint32_t)word & ((1u << shift) - 1u))) return 0;
        state->packed[f * state->channels + c] = shift ? word / (int32_t)(1u << shift) : word;
    }
    state->packet = packet; state->user = user;
    int ok = FLAC__stream_encoder_process_interleaved(state->encoder, state->packed, (uint32_t)count);
    state->packet = NULL; state->user = NULL; return ok;
}
int aede_flac_encoder_push(void *opaque, const int32_t *frames, size_t count, AedeFlacPacket packet, void *user) {
    return push(opaque, frames, count, 8, packet, user);
}
int aede_flac_source_encoder_push(void *opaque, const int32_t *frames, size_t count, AedeFlacPacket packet, void *user) {
    LiveEncoder *state = opaque;
    return state && push(state, frames, count, state->channels, packet, user);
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
