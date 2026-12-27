// AVFoundation capture for a host without a WebView. Keep one input open
// for a complete focus sequence so UVC settings survive between samples.
#import <AVFoundation/AVFoundation.h>

@interface BBVideoInput : NSObject <AVCaptureVideoDataOutputSampleBufferDelegate>
@property(nonatomic, strong) AVCaptureSession *session;
@property(nonatomic, strong) NSCondition *condition;
@property(nonatomic) BOOL waiting;
@property(nonatomic) NSUInteger width, height;
@property(nonatomic, strong) NSData *pixels;
@end

@implementation BBVideoInput
- (void)captureOutput:(AVCaptureOutput *)output didOutputSampleBuffer:(CMSampleBufferRef)sample
       fromConnection:(AVCaptureConnection *)connection {
    @autoreleasepool {
        [self.condition lock];
        CVPixelBufferRef image = CMSampleBufferGetImageBuffer(sample);
        if (self.waiting && image &&
            CVPixelBufferGetPixelFormatType(image) == kCVPixelFormatType_32BGRA &&
            CVPixelBufferLockBaseAddress(image, kCVPixelBufferLock_ReadOnly) == kCVReturnSuccess) {
            self.width = CVPixelBufferGetWidth(image);
            self.height = CVPixelBufferGetHeight(image);
            size_t stride = CVPixelBufferGetBytesPerRow(image);
            const uint8_t *base = CVPixelBufferGetBaseAddress(image);
            if (self.width && self.height && self.width <= 16384 && self.height <= 16384 &&
                self.width * self.height <= 64000000 && stride >= self.width * 4 && base) {
                NSMutableData *frame = [NSMutableData dataWithLength:self.width * self.height * 4];
                for (size_t y = 0; y < self.height; y++)
                    memcpy((uint8_t *)frame.mutableBytes + y * self.width * 4, base + y * stride, self.width * 4);
                self.pixels = frame;
                self.waiting = NO;
                [self.condition signal];
            }
            CVPixelBufferUnlockBaseAddress(image, kCVPixelBufferLock_ReadOnly);
        }
        [self.condition unlock];
    }
}
@end

void *bb_camera_open(const char *uid, unsigned width, unsigned height, bool strict, const char **error) {
    @autoreleasepool {
        @try {
            AVCaptureDevice *device = [AVCaptureDevice deviceWithUniqueID:[NSString stringWithUTF8String:uid]];
            if (!device || ![device hasMediaType:AVMediaTypeVideo]) {
                *error = "The selected camera is unavailable. Refresh camera devices.";
                return NULL;
            }
            if ([AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo] == AVAuthorizationStatusNotDetermined) {
                if (![NSBundle.mainBundle objectForInfoDictionaryKey:@"NSCameraUsageDescription"]) {
                    *error = "This executable has no camera usage description.";
                    return NULL;
                }
                dispatch_semaphore_t done = dispatch_semaphore_create(0);
                [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL granted) {
                    (void)granted;
                    dispatch_semaphore_signal(done);
                }];
                dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_SEC));
            }
            if ([AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo] != AVAuthorizationStatusAuthorized) {
                *error = "Grant this host Camera access in macOS Privacy & Security, then try again.";
                return NULL;
            }
            AVCaptureDeviceFormat *chosen = nil;
            int64_t largest = 0;
            for (AVCaptureDeviceFormat *format in device.formats) {
                CMVideoDimensions d = CMVideoFormatDescriptionGetDimensions(format.formatDescription);
                if ((unsigned)d.width == width && (unsigned)d.height == height) { chosen = format; break; }
                int64_t size = (int64_t)d.width * d.height;
                if (!strict && size > largest && size <= 64000000) { largest = size; chosen = format; }
            }
            if (!chosen) { *error = "Camera does not support the required resolution."; return NULL; }
            BBVideoInput *stream = [BBVideoInput new];
            stream.condition = [NSCondition new];
            stream.session = [AVCaptureSession new];
            AVCaptureDeviceInput *input = [AVCaptureDeviceInput deviceInputWithDevice:device error:nil];
            if (!input || ![stream.session canAddInput:input]) { *error = "Cannot open the selected camera."; return NULL; }
            [stream.session addInput:input];
            AVCaptureVideoDataOutput *output = [AVCaptureVideoDataOutput new];
            output.alwaysDiscardsLateVideoFrames = YES;
            output.videoSettings = @{(NSString *)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA)};
            [output setSampleBufferDelegate:stream queue:dispatch_queue_create("com.beambench.frames", DISPATCH_QUEUE_SERIAL)];
            if (![stream.session canAddOutput:output]) { *error = "Cannot read frames from the camera."; return NULL; }
            [stream.session addOutput:output];
            [stream.session startRunning];
            if (!stream.session.running) { *error = "Camera failed to start."; return NULL; }
            // Set the native format after startup chooses its default preset.
            // No frames are accepted until the configuration commits.
            [stream.session beginConfiguration];
            BOOL locked = [device lockForConfiguration:nil];
            @try {
                if (locked) device.activeFormat = chosen;
            } @finally {
                if (locked) [device unlockForConfiguration];
                [stream.session commitConfiguration];
            }
            if (!locked) {
                [stream.session stopRunning];
                *error = "Camera configuration is busy.";
                return NULL;
            }
            return (__bridge_retained void *)stream;
        } @catch (NSException *exception) {
            *error = "macOS could not configure the camera.";
            return NULL;
        }
    }
}

// The pointer is borrowed until the next read or close on this stream.
const uint8_t *bb_camera_read(void *handle, unsigned *width, unsigned *height) {
    @autoreleasepool {
        BBVideoInput *stream = (__bridge BBVideoInput *)handle;
        [stream.condition lock];
        stream.pixels = nil;
        stream.waiting = YES;
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:5];
        while (stream.waiting && [stream.condition waitUntilDate:deadline]) {}
        stream.waiting = NO;
        *width = (unsigned)stream.width;
        *height = (unsigned)stream.height;
        const uint8_t *data = stream.pixels.bytes;
        [stream.condition unlock];
        return data;
    }
}

void bb_camera_close(void *handle) {
    @autoreleasepool {
        BBVideoInput *stream = (__bridge_transfer BBVideoInput *)handle;
        [stream.session stopRunning];
    }
}
