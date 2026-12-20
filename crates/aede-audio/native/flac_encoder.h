/* Bounded PCM32-word input. No files, devices, resampling or channel remapping. */
#ifndef AEDE_FLAC_ENCODER_H
#define AEDE_FLAC_ENCODER_H
#include <stdint.h>
#include <stddef.h>
/* The callback borrows one complete frame only for this call; return nonzero on acceptance. */
typedef int (*AedeFlacPacket)(void *, const uint8_t *, size_t, unsigned);
void *aede_flac_encoder_new(unsigned rate, unsigned channels, unsigned bits);
int aede_flac_encoder_streaminfo(void *, uint8_t *, size_t);
/* Input is frames * eight left-aligned signed PCM32 words; only channels lanes are consumed. */
int aede_flac_encoder_push(void *, const int32_t *, size_t, AedeFlacPacket, void *);
int aede_flac_encoder_finish(void *, AedeFlacPacket, void *);
void aede_flac_encoder_free(void *);
/* File encoding uses the original channel stride and returns final STREAMINFO after finish. */
void *aede_flac_source_encoder_new(unsigned rate, unsigned channels, unsigned bits);
int aede_flac_source_encoder_push(void *, const int32_t *, size_t, AedeFlacPacket, void *);
#endif
