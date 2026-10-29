/* Read-only packet adapter to the approved BSD libFLAC reference decoder. */
#include <FLAC/stream_decoder.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>

typedef struct {
    uint8_t header[42];
    const uint8_t *packet;
    size_t bytes, position, capacity;
    int32_t *output;
    unsigned rate, channels, bits, frames;
    int failed;
} FrameInput;

static FLAC__StreamDecoderReadStatus read_frame(
    const FLAC__StreamDecoder *decoder, FLAC__byte buffer[], size_t *bytes, void *user)
{
    FrameInput *in = user;
    size_t available, count = 0;
    (void)decoder;
    if (*bytes == 0) return FLAC__STREAM_DECODER_READ_STATUS_ABORT;
    while (count < *bytes && in->position < sizeof(in->header) + in->bytes) {
        const uint8_t *source;
        if (in->position < sizeof(in->header)) {
            source = in->header + in->position;
            available = sizeof(in->header) - in->position;
        } else {
            source = in->packet + in->position - sizeof(in->header);
            available = in->bytes - (in->position - sizeof(in->header));
        }
        if (available > *bytes - count) available = *bytes - count;
        memcpy(buffer + count, source, available);
        count += available;
        in->position += available;
    }
    *bytes = count;
    return count ? FLAC__STREAM_DECODER_READ_STATUS_CONTINUE
                 : FLAC__STREAM_DECODER_READ_STATUS_END_OF_STREAM;
}

static FLAC__StreamDecoderWriteStatus write_frame(
    const FLAC__StreamDecoder *decoder, const FLAC__Frame *frame,
    const FLAC__int32 *const samples[], void *user)
{
    FrameInput *in = user;
    unsigned i, ch;
    (void)decoder;
    if (in->frames || frame->header.channels != in->channels ||
        frame->header.sample_rate != in->rate || frame->header.bits_per_sample != in->bits ||
        !frame->header.blocksize || frame->header.blocksize > in->capacity / in->channels) {
        in->failed = 1;
        return FLAC__STREAM_DECODER_WRITE_STATUS_ABORT;
    }
    for (i = 0; i < frame->header.blocksize; ++i)
        for (ch = 0; ch < in->channels; ++ch)
            in->output[(size_t)i * in->channels + ch] = samples[ch][i];
    in->frames = frame->header.blocksize;
    return FLAC__STREAM_DECODER_WRITE_STATUS_CONTINUE;
}

static FLAC__StreamDecoderTellStatus tell_frame(
    const FLAC__StreamDecoder *decoder, FLAC__uint64 *position, void *user)
{
    (void)decoder;
    *position = ((FrameInput *)user)->position;
    return FLAC__STREAM_DECODER_TELL_STATUS_OK;
}

static void frame_error(const FLAC__StreamDecoder *decoder,
    FLAC__StreamDecoderErrorStatus status, void *user)
{
    (void)decoder; (void)status;
    ((FrameInput *)user)->failed = 1;
}

int aede_flac_frame(const uint8_t *streaminfo, const uint8_t *packet, size_t bytes,
    unsigned rate, unsigned channels, unsigned bits, int32_t *output, size_t capacity)
{
    FLAC__StreamDecoder *decoder;
    FrameInput input;
    unsigned steps;
    FLAC__uint64 decoded_position = 0;
    int result = -1;
    if (!streaminfo || !packet || !output || !bytes || bytes > 16 * 1024 * 1024 ||
        channels < 1 || channels > 8 || bits < 4 || bits > 32 || !rate ||
        capacity > 1048576 || capacity < channels) return -1;
    memset(&input, 0, sizeof(input));
    memcpy(input.header, "fLaC\200\000\000\042", 8);
    memcpy(input.header + 8, streaminfo, 34);
    input.packet = packet; input.bytes = bytes; input.output = output;
    input.capacity = capacity; input.rate = rate; input.channels = channels; input.bits = bits;
    decoder = FLAC__stream_decoder_new();
    if (!decoder) return -1;
    /* Stream-wide original-integer MD5 is owned by the shared Rust adapter.
       A fresh packet decoder also supports independent container seeks. */
    FLAC__stream_decoder_set_md5_checking(decoder, false);
    if (FLAC__stream_decoder_init_stream(decoder, read_frame, NULL, tell_frame, NULL, NULL,
            write_frame, NULL, frame_error, &input) == FLAC__STREAM_DECODER_INIT_STATUS_OK) {
        if (FLAC__stream_decoder_process_until_end_of_metadata(decoder)) {
            for (steps = 0; steps < 4 && !input.frames && !input.failed; ++steps)
                if (!FLAC__stream_decoder_process_single(decoder)) break;
            /* Packets own exactly one frame. The read callback may have read
               ahead, so only libFLAC's FIFO-adjusted position proves consumption. */
            if (input.frames && !input.failed &&
                FLAC__stream_decoder_get_decode_position(decoder, &decoded_position) &&
                decoded_position == sizeof(input.header) + input.bytes)
                result = (int)input.frames;
        }
        FLAC__stream_decoder_finish(decoder);
    }
    FLAC__stream_decoder_delete(decoder);
    return result;
}
