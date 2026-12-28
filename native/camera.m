// Whether this app may use the Mac's camera, and which one is built in. Nothing here turns a camera on.
#import <AVFoundation/AVFoundation.h>
#include <unistd.h>

// 0: not asked yet, 1 and 2: refused, 3: allowed.
int apksim_ui_camera_status(void) { return (int)[AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo]; }

// macOS ends a program that asks without saying what for. The question is in the name of whoever started it, so one
// started from a terminal does not ask either.
int apksim_ui_camera_can_ask(void) { return getppid() == 1 && [NSBundle.mainBundle objectForInfoDictionaryKey:@"NSCameraUsageDescription"] != nil; }

// Asks the user, and waits for the answer. Not for the main thread.
void apksim_ui_camera_ask(void) {
    @autoreleasepool {
        dispatch_semaphore_t answered = dispatch_semaphore_create(0);
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL yes) { dispatch_semaphore_signal(answered); }];
        dispatch_semaphore_wait(answered, DISPATCH_TIME_FOREVER);
    }
}

// The unique ID of the built-in camera. False: there is none, or it does not fit.
int apksim_ui_camera_own(char *out, size_t len) {
    @autoreleasepool {
        AVCaptureDevice *own = [AVCaptureDevice defaultDeviceWithDeviceType:AVCaptureDeviceTypeBuiltInWideAngleCamera mediaType:AVMediaTypeVideo position:AVCaptureDevicePositionUnspecified];
        return own != nil && [own.uniqueID getCString:out maxLength:len encoding:NSUTF8StringEncoding];
    }
}
