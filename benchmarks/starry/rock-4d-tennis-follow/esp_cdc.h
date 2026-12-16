#ifndef TASK5_ESP_CDC_H
#define TASK5_ESP_CDC_H
/* StarryOS USBFS access for one Espressif USB Serial/JTAG device. Never claim the vendor interface. */
#include <errno.h>
#include <fcntl.h>
#include <glob.h>
#include <limits.h>
#include <linux/usbdevice_fs.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <time.h>
#include <unistd.h>

typedef unsigned char byte;
struct endpoints { unsigned int data; byte rx, tx; };
static byte descriptor[65536];
static byte query[] = {0xaa,0x55,0x21,0,0x21};
static byte response[512];
static struct usbdevfs_urb urb;

static int endpoints(const byte *d, size_t n, struct endpoints *e) {
    if (n < 27 || d[0] != 18 || d[1] != 1 ||
        memcmp(d+8, "\x3a\x30\x01\x10", 4) || d[17]!=1 ||
        d[18]!=9 || d[19]!=2) return 0;
    size_t end = 18u+d[20]+256u*d[21];
    if (end>n || end<27) return 0;
    *e=(struct endpoints){0};
    int in_data=0, acm=0, count=0;
    for (size_t i=27; i<end; i+=d[i]) {
        const byte *p=d+i;
        if (end-i<2 || p[0]<2 || p[0]>end-i) return 0;
        if (p[1]==4) {
            if (p[0]<9) return 0;
            in_data=(p[3]==0 && p[5]==10);
            if (p[3]==0 && p[5]==2 && p[6]==2) ++acm;
            if (in_data) { e->data=p[2]; ++count; }
        } else if (in_data && p[1]==5) {
            if (p[0]<7 || (p[3]&3)!=2 || !(p[2]&15) || (p[2]&0x70)) return 0;
            byte *ep=(p[2]&0x80)? &e->rx : &e->tx;
            if (*ep) return 0;
            *ep=p[2];
        }
    }
    return count==1 && acm==1 && e->rx && e->tx;
}

static long long now_ms(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC,&ts)<0) _exit(10);
    return ts.tv_sec*1000LL+ts.tv_nsec/1000000;
}

/* Starry does not currently honor USBDEVFS_BULK.timeout. Submit one URB
 * at a time and keep all buffers alive through discard and fd close. */
static int transfer(int fd, byte endpoint, byte *buffer, int len, long long end) {
    urb=(struct usbdevfs_urb){.type=USBDEVFS_URB_TYPE_BULK,.endpoint=endpoint,
                              .buffer=buffer,.buffer_length=len};
    if (ioctl(fd,USBDEVFS_SUBMITURB,&urb)<0) return -1;
    while(now_ms()<end) {
        struct usbdevfs_urb *done=NULL;
        if (ioctl(fd,USBDEVFS_REAPURBNDELAY,&done)==0) {
            if (done!=&urb || urb.status || urb.actual_length<0 || urb.actual_length>len) {
                errno=urb.status<0?-urb.status:EIO;
                return -1;
            }
            return urb.actual_length;
        }
        if (errno!=EAGAIN && errno!=EINTR) {
            int problem=errno;
            ioctl(fd,USBDEVFS_DISCARDURB,&urb);
            errno=problem;
            return -1;
        }
        usleep(2000);
    }
    ioctl(fd,USBDEVFS_DISCARDURB,&urb);
    errno=ETIMEDOUT;
    return -1;
}

static const byte *status(const byte *buf, size_t n) {
    for (size_t i=0; i+12<=n; ++i) {
        const byte *p=buf+i;
        if (memcmp(p,"\xaa\x55\x91\x07",4)) continue;
        byte checksum=0;
        for (int j=2;j<12;j++) checksum^=p[j];
        if (!checksum) return p;
    }
    return NULL;
}

static int lookup(char *chosen, size_t maxlen) {
    glob_t files={0};
    if (glob("/dev/bus/usb/[0-9][0-9][0-9]/[0-9][0-9][0-9]",0,NULL,&files)) return 0;
    int found=0;
    for (size_t i=0;i<files.gl_pathc;i++) {
        const char *name=files.gl_pathv[i];
        int fd=open(name,O_RDONLY);
        if (fd<0) { perror(name); found=-1; break; }
        ssize_t n=read(fd,descriptor,sizeof descriptor);
        close(fd);
        if (n<18) { fprintf(stderr,"cannot inspect %s\n",name); found=-1; break; }
        printf("USB %s %02x%02x:%02x%02x\n",name,descriptor[9],descriptor[8],descriptor[11],descriptor[10]);
        if (!memcmp(descriptor+8,"\x3a\x30\x01\x10",4)) {
            ++found;
            if (strlen(name)>=maxlen) { found=-1; break; }
            strcpy(chosen,name);
        }
    }
    globfree(&files);
    return found;
}

static int claim_data(int fd, struct endpoints *selected) {
    struct endpoints e;
    ssize_t n=read(fd,descriptor,sizeof descriptor);
    if (n<0 || !endpoints(descriptor,n,&e)) {
        fprintf(stderr,"CDC descriptors invalid, nothing sent\n"); return 3;
    }
    printf("CDC data=%u tx=%02x rx=%02x\n",e.data,e.tx,e.rx);
    if (ioctl(fd,USBDEVFS_CLAIMINTERFACE,&e.data)<0) { perror("claim"); return 4; }
    /* On a new StarryOS claim, xHCI creates fresh endpoint rings.
       Initialize only the two matching CDC data endpoints. */
    unsigned int tx=e.tx,rx=e.rx;
    if (ioctl(fd,USBDEVFS_CLEAR_HALT,&tx)<0) { perror("clear OUT"); return 4; }
    if (ioctl(fd,USBDEVFS_CLEAR_HALT,&rx)<0) { perror("clear IN"); return 4; }
    *selected=e;
    return 0;
}
#endif
