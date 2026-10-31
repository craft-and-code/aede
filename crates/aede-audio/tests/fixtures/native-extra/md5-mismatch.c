#include <stdio.h>
#include <stdint.h>
#include <wavpack/wavpack.h>
static int output(void *id,void *data,int32_t bytes){return fwrite(data,1,bytes,id)==(size_t)bytes;}
int main(int argc,char **argv){if(argc!=2)return 1;FILE *f=fopen(argv[1],"wb");if(!f)return 2;WavpackContext *w=WavpackOpenFileOutput(output,f,NULL);WavpackConfig c={0};c.bits_per_sample=16;c.bytes_per_sample=2;c.num_channels=2;c.channel_mask=3;c.sample_rate=48000;c.flags=CONFIG_MD5_CHECKSUM;int32_t values[128],base[8]={0,32767,-32768,1,-1,32765,33,-101};for(int i=0;i<128;i++)values[i]=base[i%8];unsigned char wrong[16]={0};int ok=w&&WavpackSetConfiguration(w,&c,64)&&WavpackPackInit(w)&&WavpackPackSamples(w,values,64)&&WavpackFlushSamples(w)&&WavpackStoreMD5Sum(w,wrong)&&WavpackFlushSamples(w);if(w)WavpackCloseFile(w);fclose(f);return ok?0:3;}
