#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Vision/Vision.h>
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    char *text;
    int32_t l;
    int32_t t;
    int32_t r;
    int32_t b;
    float score;
} TapslateVisionLine;

typedef struct {
    TapslateVisionLine *lines;
    size_t count;
    char *error;
} TapslateVisionResult;

static char *dup_nsstring(NSString *s) {
    if (!s) return strdup("");
    const char *utf8 = [s UTF8String];
    return utf8 ? strdup(utf8) : strdup("");
}

TapslateVisionResult tapslate_vision_recognize(const uint8_t *rgba, int32_t width, int32_t height, int32_t fast) {
    TapslateVisionResult res = { NULL, 0, NULL };
    if (!rgba || width <= 0 || height <= 0) {
        return res;
    }

    @autoreleasepool {
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGDataProviderRef provider = CGDataProviderCreateWithData(NULL, rgba, (size_t)width * (size_t)height * 4, NULL);
        CGImageRef cgImg = NULL;
        if (cs && provider) {
            cgImg = CGImageCreate(
                (size_t)width,
                (size_t)height,
                8,
                32,
                (size_t)width * 4,
                cs,
                kCGBitmapByteOrder32Big | kCGImageAlphaNoneSkipLast,
                provider,
                NULL,
                false,
                kCGRenderingIntentDefault
            );
        }
        if (provider) CGDataProviderRelease(provider);
        if (cs) CGColorSpaceRelease(cs);
        if (!cgImg) {
            res.error = strdup("CGImageCreate failed");
            return res;
        }

        VNRecognizeTextRequest *req = [[VNRecognizeTextRequest alloc] init];
        req.recognitionLevel = fast ? VNRequestTextRecognitionLevelFast : VNRequestTextRecognitionLevelAccurate;
        req.usesLanguageCorrection = YES;
        req.minimumTextHeight = 0.0f;
        NSUInteger curRev = [VNRecognizeTextRequest currentRevision];
        req.revision = curRev;
        if (curRev >= 3 && [req respondsToSelector:@selector(setAutomaticallyDetectsLanguage:)]) {
            [req setValue:@YES forKey:@"automaticallyDetectsLanguage"];
        } else {
            req.recognitionLanguages = @[@"zh-Hans", @"zh-Hant", @"en-US"];
        }

        VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:cgImg options:@{}];
        NSError *err = nil;
        BOOL ok = [handler performRequests:@[req] error:&err];
        CGImageRelease(cgImg);

        if (!ok) {
            res.error = dup_nsstring(err ? err.localizedDescription : @"VNImageRequestHandler failed");
            return res;
        }

        NSArray<VNRecognizedTextObservation *> *obsList = req.results;
        if (!obsList || obsList.count == 0) {
            return res;
        }

        TapslateVisionLine *lines = (TapslateVisionLine *)calloc(obsList.count, sizeof(TapslateVisionLine));
        if (!lines) {
            res.error = strdup("out of memory");
            return res;
        }

        size_t outCount = 0;
        double W = (double)width;
        double H = (double)height;
        for (VNRecognizedTextObservation *obs in obsList) {
            VNRecognizedText *top = [obs topCandidates:1].firstObject;
            if (!top || top.string.length == 0) continue;

            CGRect bb = obs.boundingBox;
            int32_t l = (int32_t)llround(bb.origin.x * W);
            int32_t r = (int32_t)llround((bb.origin.x + bb.size.width) * W);
            int32_t t = (int32_t)llround((1.0 - (bb.origin.y + bb.size.height)) * H);
            int32_t b = (int32_t)llround((1.0 - bb.origin.y) * H);

            if (l < 0) l = 0;
            if (t < 0) t = 0;
            if (r > width) r = width;
            if (b > height) b = height;
            if (r <= l) r = (l < width) ? (l + 1) : l;
            if (b <= t) b = (t < height) ? (t + 1) : t;
            if (r <= l || b <= t) continue;

            float score = top.confidence;
            if (score <= 0.0f) score = obs.confidence;

            lines[outCount].text = dup_nsstring(top.string);
            lines[outCount].l = l;
            lines[outCount].t = t;
            lines[outCount].r = r;
            lines[outCount].b = b;
            lines[outCount].score = score;
            outCount++;
        }

        res.lines = lines;
        res.count = outCount;
    }

    return res;
}

void tapslate_vision_free(TapslateVisionResult res) {
    if (res.lines) {
        for (size_t i = 0; i < res.count; i++) {
            free(res.lines[i].text);
        }
        free(res.lines);
    }
    if (res.error) {
        free(res.error);
    }
}
