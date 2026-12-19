#import <Vision/Vision.h>

// The caller owns the BGRA page for the duration of this synchronous request.
// Return immutable JSON so Vision objects never cross the worker boundary.
NSData *book_recognize(const uint8_t *pixels, size_t width, size_t height)
    __attribute__((ns_returns_retained));

NSData *book_recognize(const uint8_t *pixels, size_t width, size_t height) {
    @autoreleasepool {
        CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
        CGDataProviderRef data = CGDataProviderCreateWithData(NULL, pixels, width * height * 4, NULL);
        CGImageRef image = CGImageCreate(width, height, 8, 32, width * 4, space,
            kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst,
            data, NULL, false, kCGRenderingIntentDefault);
        CGDataProviderRelease(data);
        CGColorSpaceRelease(space);
        if (!image) return nil;
        VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
        CGImageRelease(image);
        VNRecognizeTextRequest *request = [VNRecognizeTextRequest new];
        request.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
        if (@available(macOS 13.0, *)) request.automaticallyDetectsLanguage = YES;
        if (![handler performRequests:@[request] error:nil]) return nil;
        NSMutableArray *lines = [NSMutableArray array];
        for (VNRecognizedTextObservation *observation in request.results) {
            VNRecognizedText *candidate = [observation topCandidates:1].firstObject;
            if (!candidate.string.length) continue;
            NSMutableArray *words = [NSMutableArray array];
            NSString *text = candidate.string;
            NSCharacterSet *spaces = NSCharacterSet.whitespaceAndNewlineCharacterSet;
            NSUInteger i = 0;
            while (i < text.length) {
                if ([spaces characterIsMember:[text characterAtIndex:i]]) { i++; continue; }
                NSUInteger start = i++;
                while (i < text.length && ![spaces characterIsMember:[text characterAtIndex:i]]) i++;
                NSRange range = NSMakeRange(start, i-start);
                VNRectangleObservation *word = [candidate boundingBoxForRange:range error:nil];
                CGRect rect = word ? word.boundingBox : observation.boundingBox;
                [words addObject:@[[text substringWithRange:range], @[@(CGRectGetMinX(rect)),
                    @(1-CGRectGetMaxY(rect)), @(CGRectGetMaxX(rect)), @(1-CGRectGetMinY(rect))]]];
            }
            if (words.count) [lines addObject:words];
        }
        return [NSJSONSerialization dataWithJSONObject:lines options:0 error:nil];
    }
}
