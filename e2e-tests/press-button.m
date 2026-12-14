// Presses the buttons of an app's own dialogs, for the update test on macOS.
//
// From outside the app this needs a permission that macOS asks the user for.
// So update.R starts the app with this library in DYLD_INSERT_LIBRARIES, which
// macOS allows only for an app without the hardened runtime: never for one that
// is signed for others. The app itself is not changed.
//
// SMOKE_PRESS is the path of a file. Each line added to it is the title of a
// button, or "menu:" and the start of a menu item's title. The library waits
// until it is there, presses it, and goes on to the next line. Every 10 s of
// waiting it prints the app's windows and their buttons.
#import <AppKit/AppKit.h>

static NSString *path;
static NSUInteger pressed;
static NSUInteger waited;

static NSButton *buttonIn(NSView *view, NSString *title) {
  if ([view isKindOfClass:[NSButton class]] && [((NSButton *)view).title isEqualToString:title]) {
    return (NSButton *)view;
  }
  for (NSView *child in view.subviews) {
    NSButton *found = buttonIn(child, title);
    if (found) return found;
  }
  return nil;
}

static void listButtons(NSView *view, NSMutableArray<NSString *> *titles) {
  if ([view isKindOfClass:[NSButton class]]) [titles addObject:((NSButton *)view).title];
  for (NSView *child in view.subviews) listButtons(child, titles);
}

static void listWindows(NSString *what) {
  fprintf(stderr, "[press-button] waiting for %s; the windows:\n", what.UTF8String);
  for (NSWindow *window in NSApp.windows) {
    if (!window.visible) continue;
    NSMutableArray<NSString *> *titles = [NSMutableArray array];
    listButtons(window.contentView, titles);
    fprintf(stderr, "[press-button]   '%s' with the buttons '%s'\n", window.title.UTF8String,
            [titles componentsJoinedByString:@"', '"].UTF8String);
  }
}

static BOOL chooseMenuItem(NSString *title) {
  for (NSMenuItem *top in NSApp.mainMenu.itemArray) {
    for (NSMenuItem *item in top.submenu.itemArray) {
      if ([item.title hasPrefix:title]) {
        [top.submenu performActionForItemAtIndex:[top.submenu indexOfItem:item]];
        return YES;
      }
    }
  }
  return NO;
}

static BOOL press(NSString *what) {
  if ([what hasPrefix:@"menu:"]) {
    return chooseMenuItem([what substringFromIndex:5]);
  }
  for (NSWindow *window in NSApp.windows) {
    NSButton *button = window.visible ? buttonIn(window.contentView, what) : nil;
    if (button) {
      [button performClick:nil];
      return YES;
    }
  }
  return NO;
}

static void next(void) {
  NSString *text = [NSString stringWithContentsOfFile:path encoding:NSUTF8StringEncoding error:nil];
  NSArray<NSString *> *lines = [text componentsSeparatedByString:@"\n"];
  // The text after the last line break is empty, or a line still being written.
  if (pressed + 1 >= lines.count) return;
  NSString *what = lines[pressed];
  pressed++;
  if (press(what)) {
    waited = 0;
    fprintf(stderr, "[press-button] %s\n", what.UTF8String);
  } else {
    pressed--;
    waited++;
    if (waited % 20 == 0) listWindows(what);
  }
}

__attribute__((constructor)) static void start(void) {
  const char *file = getenv("SMOKE_PRESS");
  // Not for the programs that the app starts.
  unsetenv("DYLD_INSERT_LIBRARIES");
  if (!file) return;
  path = [NSString stringWithUTF8String:file];
  unsetenv("SMOKE_PRESS");
  static dispatch_source_t timer;
  timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
  dispatch_source_set_timer(timer, DISPATCH_TIME_NOW, NSEC_PER_SEC / 2, NSEC_PER_SEC / 10);
  dispatch_source_set_event_handler(timer, ^{ next(); });
  dispatch_resume(timer);
}
