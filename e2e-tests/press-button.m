// Presses the buttons of an app's own dialogs, for the update test on macOS.
//
// From outside the app this needs a permission that macOS asks the user for.
// So update.R starts the app with this library in DYLD_INSERT_LIBRARIES, which
// macOS allows only for an app without the hardened runtime: never for one that
// is signed for others. The app itself is not changed.
//
// SMOKE_PRESS is the path of a file. Each line added to it is the title of a
// button, or "menu:" and the start of a menu item's title. The library waits
// until it is there, presses it, and goes on to the next line.
#import <AppKit/AppKit.h>

static NSString *path;
static NSUInteger pressed;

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
    fprintf(stderr, "[press-button] %s\n", what.UTF8String);
  } else {
    pressed--;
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
