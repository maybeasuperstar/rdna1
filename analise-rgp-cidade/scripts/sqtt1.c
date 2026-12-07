// Decoder de SQTT (bitstream tt v1/2, gfx10) escrito do zero a partir das tabelas publicas MIT da AMD (rocprof-trace-decoder).
// Uso: sqtt1 <raw.bin> <outprefix>
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
enum {UNK,EVENT,EVSYNC,REG,REGINIT,VALU,IMM1,IMM,WRDY,NEWPC,WEND,WSTART,WSTARTEXT,WALLOC,SDATA,SDATAS,UTIL,TIME,NOP,MISC,TS,HDR,INST};
typedef struct{uint8_t type,len,tb,te;}Info;
static Info T[256];
static void add(int type,int pat,int plen,int len,int tb,int te){for(int i=pat;i<256;i+=1<<plen){T[i]=(Info){type,len,tb,te};}}
static const uint8_t* D; static size_t NB;
static inline uint64_t peek(size_t pos){size_t b=pos>>3;int s=pos&7;uint64_t v=0;
  if(b+8<=NB){memcpy(&v,D+b,8);}else{for(int i=0;i<8&&b+i<NB;i++)v|=(uint64_t)D[b+i]<<(8*i);}
  v>>=s; if(s&&b+8<NB)v|=(uint64_t)D[b+8]<<(64-s); return v;}
#pragma pack(push,1)
typedef struct{int64_t begin,end;uint8_t cu,simd,slot,pipe,me,queue,disp,count;uint32_t pad;}Wave; // cu = sa<<7|wgp
typedef struct{int64_t t;uint32_t addr,data;uint8_t cs,me,pipe,ctx;uint32_t pad;}Reg;
typedef struct{int64_t t;uint32_t data;uint16_t sync;uint8_t type,me,pipe,vmid;uint16_t pad;}RegInit;
typedef struct{int64_t t;uint8_t id,bop,evtype,pipe,me,sync;uint16_t pad;}Evt;
typedef struct{int64_t t;uint32_t data;uint8_t cu,simd,wave,sh;uint32_t pad;}Sdata;
typedef struct{int64_t t;uint8_t f;uint8_t pad[7];}Misc;
typedef struct{int64_t shader,rt;}Rt;
#pragma pack(pop)
int main(int argc,char**argv){
  FILE*f=fopen(argv[1],"rb");fseek(f,0,SEEK_END);NB=ftell(f);fseek(f,0,SEEK_SET);uint8_t*buf=malloc(NB+16);fread(buf,1,NB,f);fclose(f);memset(buf+NB,0,16);D=buf;
  for(int i=0;i<256;i++)T[i]=(Info){UNK,4,0,0};
  add(INST,2,3,20,4,7);add(VALU,3,3,12,3,6);add(IMM1,13,4,12,4,7);add(IMM,4,5,24,5,8);add(WRDY,20,5,24,5,8);
  add(NEWPC,0x21,7,64,8,11);add(WSTART,12,5,32,5,7);add(WSTARTEXT,28,5,48,5,7);add(WALLOC,5,5,20,5,8);add(WEND,21,5,20,5,8);
  add(SDATA,6,5,52,5,8);add(SDATAS,22,5,28,5,8);add(UTIL,0x31,7,64,7,9);add(TIME,8,4,8,4,8);add(NOP,0,4,4,0,0);
  add(MISC,0x51,7,24,7,16);add(EVENT,0x61,8,24,8,11);add(EVSYNC,0xe1,8,32,8,11);add(REG,9,4,64,4,7);add(REGINIT,0x71,7,64,7,10);
  add(TS,1,7,64,16,64);add(HDR,0x11,7,64,0,0);
  char nm[512];
  #define OPEN(x,n) snprintf(nm,512,"%s.%s",argv[2],n);FILE*x=fopen(nm,"wb");
  OPEN(fw,"waves")OPEN(fr,"regs")OPEN(fi,"reginit")OPEN(fe,"events")OPEN(fs,"sdata")OPEN(fm,"misc")OPEN(frt,"rt")
  size_t pos=0,end=NB*8; int64_t now=0;
  static Wave open_[2][8][4][32]; static uint8_t isopen[2][8][4][32]; // sa,wgp(8),simd,slot
  uint64_t cnt[32]={0}; uint64_t ntok=0; uint64_t unk=0, wunmatched=0, wends=0, nwaves=0;
  uint64_t hdrword=0; int nhdr=0; int64_t first=0,last=0; int havefirst=0;
  while(pos+8<=end){
    uint64_t cur=peek(pos); Info in=T[cur&0xff];
    if(in.type==NOP){pos+=4;continue;}
    int len=in.len; 
    if(in.type==TS){ int ty=(cur>>14)&3; uint64_t tm=cur>>16; if(ty==1)now+=tm; else if(ty==2){Rt r={now,(int64_t)tm};fwrite(&r,sizeof r,1,frt);} pos+=len;cnt[TS]++;continue;}
    uint64_t mask=(in.te>in.tb)?((1ull<<(in.te-in.tb))-1):0;
    now+=(int64_t)((cur>>in.tb)&mask)+(in.type==TIME?4:0);
    pos+=len; cnt[in.type]++; ntok++;
    int64_t t=now; if(in.type==WRDY)t-=1;
    if(!havefirst){first=now;havefirst=1;} last=now;
    switch(in.type){
    case HDR: if(!nhdr)hdrword=cur; nhdr++; break;
    case UNK: unk++; break;
    case WSTART: case WSTARTEXT:{
      int sa=(cur>>7)&1,simd=(cur>>8)&3,wgp=(cur>>10)&7,wid=(cur>>13)&31;
      Wave w={t,-1,(uint8_t)((sa<<7)|wgp),(uint8_t)simd,(uint8_t)wid,(uint8_t)((cur>>21)&3),(uint8_t)((cur>>23)&1),(uint8_t)((cur>>18)&7),(uint8_t)((cur>>24)&1),(uint8_t)((cur>>25)&127),0};
      if(isopen[sa][wgp][simd][wid]){ // sem end casado
        wunmatched++; }
      open_[sa][wgp][simd][wid]=w;isopen[sa][wgp][simd][wid]=1;nwaves++;break;}
    case WEND:{
      int sa=(cur>>8)&1,simd=(cur>>9)&3,wgp=(cur>>11)&7,wid=(cur>>15)&31; wends++;
      if(isopen[sa][wgp][simd][wid]){Wave w=open_[sa][wgp][simd][wid];w.end=t;fwrite(&w,sizeof w,1,fw);isopen[sa][wgp][simd][wid]=0;}
      else wunmatched++; break;}
    case REG:{Reg r={t,(uint32_t)((cur>>16)&0xffff),(uint32_t)(cur>>32),(uint8_t)((cur>>15)&1),(uint8_t)((cur>>9)&3),(uint8_t)((cur>>7)&3),(uint8_t)((cur>>12)&7),0};fwrite(&r,sizeof r,1,fr);break;}
    case REGINIT:{RegInit r={t,(uint32_t)((cur>>20)&0xffffffffu),(uint16_t)((cur>>52)&0x3ff),(uint8_t)((cur>>18)&3),(uint8_t)((cur>>16)&3),(uint8_t)((cur>>14)&3),(uint8_t)((cur>>10)&15),0};fwrite(&r,sizeof r,1,fi);break;}
    case EVENT: case EVSYNC:{Evt e={t,(uint8_t)((cur>>18)&63),(uint8_t)((cur>>11)&1),(uint8_t)((cur>>12)&3),(uint8_t)((cur>>14)&3),(uint8_t)((cur>>16)&3),(uint8_t)(in.type==EVSYNC),0};fwrite(&e,sizeof e,1,fe);break;}
    case SDATA: case SDATAS:{int sh=in.type==SDATAS;Sdata s={t,sh?(uint32_t)((cur>>20)&0xff):(uint32_t)((cur>>20)&0xffffffffu),(uint8_t)((((cur>>8)&1)<<7)|((cur>>11)&7)),(uint8_t)((cur>>9)&3),(uint8_t)((cur>>15)&31),(uint8_t)(sh|(((cur>>14)&1)<<1)),0};fwrite(&s,sizeof s,1,fs);break;}
    case MISC:{Misc m={t,(uint8_t)((cur>>16)&0xff),{0}};fwrite(&m,sizeof m,1,fm);break;}
    default: break;}
  }
  uint64_t still=0; for(int a=0;a<2;a++)for(int b=0;b<8;b++)for(int c=0;c<4;c++)for(int d=0;d<32;d++)still+=isopen[a][b][c][d];
  printf("bits=%zu tokens=%llu first=%lld last=%lld span_cycles=%lld hdr=0x%llx nhdr=%d\n",end,(unsigned long long)ntok,(long long)first,(long long)last,(long long)(last-first),(unsigned long long)hdrword,nhdr);
  printf("unknown=%llu wave_starts=%llu wave_ends=%llu unmatched=%llu still_open=%llu\n",(unsigned long long)unk,(unsigned long long)nwaves,(unsigned long long)wends,(unsigned long long)wunmatched,(unsigned long long)still);
  const char* names[]={"UNK","EVENT","EVSYNC","REG","REGINIT","VALU","IMM1","IMM","WRDY","NEWPC","WEND","WSTART","WSTARTEXT","WALLOC","SDATA","SDATAS","UTIL","TIME","NOP","MISC","TS","HDR","INST"};
  for(int i=0;i<23;i++)if(cnt[i])printf("  %s=%llu\n",names[i],(unsigned long long)cnt[i]);
  return 0;}
