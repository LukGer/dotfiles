#import <WebKit/WebKit.h>

@interface Render : NSObject <WKNavigationDelegate>
@property WKWebView *view;
@property NSDictionary *shot;
@property NSString *script;
@property BOOL done;
@property BOOL failed;
@end

@implementation Render
- (void)fail:(NSString *)reason {
    fprintf(stderr, "%s: %s\n", [self.shot[@"viewport"] UTF8String], reason.UTF8String);
    self.failed = YES;
    self.done = YES;
}

- (void)webView:(WKWebView *)view didFailProvisionalNavigation:(WKNavigation *)nav withError:(NSError *)error {
    [self fail:error.localizedDescription];
}

- (void)webView:(WKWebView *)view didFailNavigation:(WKNavigation *)nav withError:(NSError *)error {
    [self fail:error.localizedDescription];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)view {
    [self fail:@"WebKit content process terminated"];
}

- (void)webView:(WKWebView *)view decidePolicyForNavigationResponse:(WKNavigationResponse *)response
 decisionHandler:(void (^)(WKNavigationResponsePolicy))decide {
    if (response.isForMainFrame && [response.response isKindOfClass:NSHTTPURLResponse.class]) {
        NSInteger status = ((NSHTTPURLResponse *)response.response).statusCode;
        if (status >= 400) {
            [self fail:[NSString stringWithFormat:@"HTTP %ld", (long)status]];
            decide(WKNavigationResponsePolicyCancel);
            return;
        }
    }
    decide(WKNavigationResponsePolicyAllow);
}

- (void)webView:(WKWebView *)view didFinishNavigation:(WKNavigation *)nav {
    [view callAsyncJavaScript:self.script arguments:@{} inFrame:nil inContentWorld:WKContentWorld.pageWorld
        completionHandler:^(id state, NSError *error) {
        if (self.done) return;
        if (error || ![state isEqual:@"ready"]) {
            [self fail:error.localizedDescription ?: [state description]];
            return;
        }
        [view takeSnapshotWithConfiguration:nil completionHandler:^(NSImage *image, NSError *error) {
            if (self.done) return;
            if (!image) { [self fail:error.localizedDescription]; return; }
            CGImageRef pixels = [image CGImageForProposedRect:NULL context:nil hints:nil];
            NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithCGImage:pixels];
            NSData *png = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
            if (![png writeToFile:self.shot[@"file"] atomically:YES]) {
                [self fail:@"Could not write PNG"];
                return;
            }
            self.done = YES;
        }];
    }];
}
@end

int proof_render(const char *json, bool shared) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
        NSArray *shots = [NSJSONSerialization JSONObjectWithData:[@(json) dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
        if (!shots.count) return 1;
        static NSMutableArray<WKWebView *> *pool;
        if (shared && !pool) pool = [NSMutableArray array];
        WKWebViewConfiguration *config = [WKWebViewConfiguration new];
        config.websiteDataStore = pool.firstObject.configuration.websiteDataStore ?: WKWebsiteDataStore.nonPersistentDataStore;
        NSString *errors = @"window.__proofErrors = []; addEventListener('error', event => {"
            "const url = event.target?.src || event.target?.href;"
            "if (url) window.__proofErrors.push(new URL(url, location.href).pathname);"
            "}, true);";
        [config.userContentController addUserScript:[[WKUserScript alloc] initWithSource:errors
            injectionTime:WKUserScriptInjectionTimeAtDocumentStart forMainFrameOnly:YES]];
        const NSUInteger parallelism = 4;
        for (NSUInteger i = 0; i < shots.count; i += parallelism) @autoreleasepool {
            NSRange range = NSMakeRange(i, MIN(parallelism, shots.count - i));
            NSMutableArray<Render *> *batch = [NSMutableArray array];
            for (NSDictionary *task in [shots subarrayWithRange:range]) {
                NSDictionary *shot = task[@"shot"];
                NSURL *address = [NSURL URLWithString:task[@"url"]];
                if (!address.host) return 1;
                Render *render = [Render new];
                render.script = [@"return " stringByAppendingString:task[@"script"]];
                render.shot = shot;
                NSRect frame = NSMakeRect(0, 0, [shot[@"width"] doubleValue], [shot[@"height"] doubleValue]);
                if (batch.count < pool.count) {
                    render.view = pool[batch.count];
                    render.view.frame = frame;
                } else {
                    render.view = [[WKWebView alloc] initWithFrame:frame configuration:config];
                    [pool addObject:render.view];
                }
                render.view.navigationDelegate = render;
                [batch addObject:render];
                [render.view loadRequest:[NSURLRequest requestWithURL:address
                    cachePolicy:NSURLRequestReloadIgnoringLocalCacheData timeoutInterval:20]];
            }
            NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:20];
            for (Render *render in batch) {
                while (!render.done && deadline.timeIntervalSinceNow > 0) {
                    @autoreleasepool {
                        [NSRunLoop.currentRunLoop runMode:NSDefaultRunLoopMode beforeDate:deadline];
                    }
                }
                if (!render.done) [render fail:@"WebKit navigation or capture timed out"];
                if (render.failed) {
                    for (Render *other in batch) {
                        other.done = YES;
                        other.view.navigationDelegate = nil;
                        [other.view stopLoading];
                    }
                    [pool removeAllObjects];
                    return 1;
                }
            }
        }
        return 0;
    }
}
