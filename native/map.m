// Apple's map, to pick a place on, and its search. MapKit is loaded with the first use and not linked: it is large, and
// most never open the map. So its classes are asked for by name. Nothing here asks where this Mac is.
#import <AppKit/AppKit.h>
#import <MapKit/MapKit.h>

// MKMapItem has its place elsewhere from macOS 26 on, and here before that.
#pragma clang diagnostic ignored "-Wdeprecated-declarations"

static Class named(NSString *name) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{ [[NSBundle bundleWithPath:@"/System/Library/Frameworks/MapKit.framework"] load]; });
    return NSClassFromString(name);
}

// Whether it is on the Earth. MapKit throws at a place that is not.
static BOOL real(CLLocationCoordinate2D at) { return fabs(at.latitude) <= 90 && fabs(at.longitude) <= 180; }

@interface VangiMap : NSObject <NSGestureRecognizerDelegate>
@property (strong) MKMapView *view;
@property (strong) MKPointAnnotation *pin;
@property void (*picked)(void *, double, double);
@property void *to;
@property NSUInteger click;
@end

@implementation VangiMap
- (void)move:(CLLocationCoordinate2D)at {
    [self.view removeAnnotation:self.pin];
    self.pin.coordinate = at;
    [self.view addAnnotation:self.pin];
}
// A double click zooms, and moves nothing: so a click counts once no other has followed.
- (void)clicked:(NSClickGestureRecognizer *)by {
    NSUInteger mine = ++self.click;
    if (NSApp.currentEvent.clickCount > 1) { return; }
    CLLocationCoordinate2D at = [self.view convertPoint:[by locationInView:self.view] toCoordinateFromView:self.view];
    if (!real(at)) { return; }
    __weak VangiMap *weak = self;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(0.25 * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
        VangiMap *me = weak;
        if (me == nil || me.click != mine || me.picked == NULL) { return; }
        [me move:at];
        me.picked(me.to, at.latitude, at.longitude);
    });
}
// The map's own buttons are not places.
- (BOOL)gestureRecognizer:(NSGestureRecognizer *)g shouldAttemptToRecognizeWithEvent:(NSEvent *)event {
    NSView *hit = [self.view hitTest:[self.view.superview convertPoint:event.locationInWindow fromView:nil]];
    for (; hit != nil && hit != self.view; hit = hit.superview) {
        if ([hit isKindOfClass:NSControl.class] || [hit isKindOfClass:named(@"MKZoomControl")] || [hit isKindOfClass:named(@"MKCompassButton")]) { return NO; }
    }
    return YES;
}
- (BOOL)gestureRecognizer:(NSGestureRecognizer *)g shouldRecognizeSimultaneouslyWithGestureRecognizer:(NSGestureRecognizer *)other { return YES; }
@end

// Fills `into`, an NSView. `picked` is called on the main thread with `to`, until `vangi_map_free`. All of these are for the main thread.
void *vangi_map_new(void *into, double lat, double lon, void (*picked)(void *, double, double), void *to) {
    @autoreleasepool {
        NSView *box = (__bridge NSView *)into;
        CLLocationCoordinate2D at = { lat, lon };
        if (!real(at)) { return NULL; }
        MKMapView *view = [[named(@"MKMapView") alloc] initWithFrame:box.bounds];
        if (view == nil) { return NULL; }
        VangiMap *me = [VangiMap new];
        me.view = view;
        me.pin = [named(@"MKPointAnnotation") new];
        me.picked = picked;
        me.to = to;
        view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        view.showsZoomControls = YES;
        view.rotateEnabled = NO;
        view.pitchEnabled = NO;
        [box addSubview:view];
        NSClickGestureRecognizer *click = [[NSClickGestureRecognizer alloc] initWithTarget:me action:@selector(clicked:)];
        click.delegate = me;
        click.delaysPrimaryMouseButtonEvents = NO;
        [view addGestureRecognizer:click];
        view.region = MKCoordinateRegionMake(at, MKCoordinateSpanMake(0.12, 0.12));
        [me move:at];
        return (void *)CFBridgingRetain(me);
    }
}

// Goes to a place that was not picked on the map. `span`: how many degrees of it to show, or 0 for as many as now.
void vangi_map_show(void *map, double lat, double lon, double span) {
    @autoreleasepool {
        VangiMap *me = (__bridge VangiMap *)map;
        CLLocationCoordinate2D at = { lat, lon };
        if (!real(at)) { return; }
        me.click++;
        [me move:at];
        MKCoordinateSpan now = me.view.region.span;
        if (span > 0) { now = MKCoordinateSpanMake(MIN(span, 60), MIN(span, 60)); }
        MKCoordinateRegion fits = [me.view regionThatFits:MKCoordinateRegionMake(at, now)];
        // The map ends at 85 degrees. Around a place beyond, no region fits, and MapKit throws when it is told to show that: its edge then.
        if (!real(fits.center)) { at.latitude = at.latitude > 0 ? 84 : -84; fits = [me.view regionThatFits:MKCoordinateRegionMake(at, now)]; }
        if (real(fits.center)) { [me.view setRegion:fits animated:YES]; }
    }
}

void vangi_map_free(void *map) {
    @autoreleasepool {
        VangiMap *me = CFBridgingRelease(map);
        me.picked = NULL;
        [me.view removeFromSuperview];
    }
}

// ── search ─────────────────────────────────────────────────────────────────

static NSString *plain(NSString *s) { return [[s ?: @"" componentsSeparatedByCharactersInSet:NSCharacterSet.controlCharacterSet] componentsJoinedByString:@" "]; }

// Runs `start` on the main thread and waits for what it hands to its argument. Never call it there.
static char *wait_for(void (^start)(void (^)(NSString *))) {
    __block NSString *said = nil;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    dispatch_async(dispatch_get_main_queue(), ^{ start(^(NSString *s) { if (said == nil) { said = s; dispatch_semaphore_signal(done); } }); });
    return dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC)) == 0 ? strdup(said.UTF8String) : strdup("!");
}

@interface VangiGuess : NSObject <MKLocalSearchCompleterDelegate>
@property (strong) MKLocalSearchCompleter *from;
@property (copy) void (^tell)(NSString *);
@property (strong) VangiGuess *me; // until it has answered
@end
@implementation VangiGuess
- (void)end:(NSString *)said { self.tell(said); self.from.delegate = nil; self.me = nil; }
- (void)completerDidUpdateResults:(MKLocalSearchCompleter *)c {
    NSMutableString *all = [NSMutableString string];
    int n = 0;
    for (MKLocalSearchCompletion *r in c.results) {
        if (n++ == 5) { break; }
        [all appendFormat:@"%@\t%@\n", plain(r.title), plain(r.subtitle)];
    }
    [self end:all];
}
- (void)completer:(MKLocalSearchCompleter *)c didFailWithError:(NSError *)e { [self end:e.code == MKErrorPlacemarkNotFound ? @"" : @"!"]; }
@end

// What these letters may be the start of, each `NAME\tWHERE\n`; or `!` when Apple does not answer. For `free`.
char *vangi_map_guess(const char *words) {
    @autoreleasepool {
        NSString *typed = @(words);
        return wait_for(^(void (^tell)(NSString *)) {
            VangiGuess *g = [VangiGuess new];
            g.me = g;
            g.tell = tell;
            g.from = [named(@"MKLocalSearchCompleter") new];
            if (g.from == nil) { [g end:@"!"]; return; }
            g.from.delegate = g;
            // Places with an address, not things to look for such as "coffee near me".
            g.from.resultTypes = MKLocalSearchCompleterResultTypeAddress | MKLocalSearchCompleterResultTypePointOfInterest;
            g.from.queryFragment = typed;
        });
    }
}

// Where that is: `NAME\tLATITUDE\tLONGITUDE\tDEGREES`, nothing, or `!`. For `free`.
char *vangi_map_find(const char *words) {
    @autoreleasepool {
        NSString *typed = @(words);
        return wait_for(^(void (^tell)(NSString *)) {
            MKLocalSearchRequest *ask = [named(@"MKLocalSearchRequest") new];
            ask.naturalLanguageQuery = typed;
            MKLocalSearch *search = [[named(@"MKLocalSearch") alloc] initWithRequest:ask];
            if (search == nil) { tell(@"!"); return; }
            [search startWithCompletionHandler:^(MKLocalSearchResponse *found, NSError *e) {
                (void)search;
                MKMapItem *first = found.mapItems.firstObject;
                if (first == nil) { tell(e == nil || e.code == MKErrorPlacemarkNotFound ? @"" : @"!"); return; }
                CLLocationCoordinate2D at = first.placemark.coordinate;
                tell([NSString stringWithFormat:@"%@\t%f\t%f\t%f", plain(first.name), at.latitude, at.longitude, found.mapItems.count == 1 ? found.boundingRegion.span.latitudeDelta : 0.05]);
            }];
        });
    }
}
