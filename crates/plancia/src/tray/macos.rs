//! The icon in the menu bar of macOS: an `NSStatusItem` with a menu of
//! two rows, and the Dock icon, which brings the window back as well.
//!
//! AppKit is the main thread's, and the tray's subscription runs on the
//! async runtime, so everything here is handed to the main queue, which
//! the window's event loop drains. Nothing waits for it: the icon says
//! it is there with [`Event::Ready`].

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem};
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager, NSData, NSObject, NSSize, NSString};

use super::{Event, QUIT, SHOW};

/// The side of the icon in points: what the menu bar draws its icons at.
const POINTS: f64 = 18.0;
/// The side of the picture in pixels: twice the points, for a Retina
/// display, which every Mac of the last years has.
pub const PIXELS: u32 = 36;

/// `NSVariableStatusItemLength`: as wide as what is in it.
const AS_WIDE_AS_NEEDED: f64 = -1.0;
/// `kCoreEventClass` and `kAEReopenApplication`: the Apple event of a
/// press on the Dock icon of an app that is already running.
const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
const REOPEN_APPLICATION: u32 = u32::from_be_bytes(*b"rapp");

/// The icon that is in the menu bar now, and where to report to.
struct Shown {
    /// Which [`install`] put it there, so that only its own [`Guard`]
    /// takes it away.
    id: u64,
    item: Retained<NSStatusItem>,
    say: Box<dyn Fn(Event)>,
}

thread_local! {
    /// The main thread's. The menu's rows and the Apple event hold their
    /// target weakly, so it is kept here, for good.
    static TARGET: RefCell<Option<Retained<Target>>> = const { RefCell::new(None) };
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

static INSTALLS: AtomicU64 = AtomicU64::new(0);

fn say(event: Event) {
    SHOWN.with_borrow(|shown| {
        if let Some(shown) = shown {
            (shown.say)(event);
        }
    });
}

/// Bring Plancia in front of the other apps: a window opened from the
/// menu bar would otherwise open behind them.
fn come_forward(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
}

define_class!(
    // SAFETY: `NSObject` asks nothing of its subclasses, and `Target`
    // has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PlanciaMenuBarTarget"]
    struct Target;

    impl Target {
        /// "Show Plancia" in the menu.
        #[unsafe(method(show:))]
        fn show(&self, _sender: Option<&AnyObject>) {
            come_forward(self.mtm());
            say(Event::Show);
        }

        /// "Quit" in the menu.
        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            say(Event::Quit);
        }

        /// The Dock icon was pressed while Plancia runs. This takes the
        /// place of AppKit's own answer, so what that did is done here:
        /// a window that is in the Dock comes out of it. A window that
        /// was closed is the app's to open again.
        #[unsafe(method(reopen:withReplyEvent:))]
        fn reopen(&self, _event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            let app = NSApplication::sharedApplication(self.mtm());
            for window in app.windows().iter() {
                if window.isMiniaturized() {
                    window.deminiaturize(None);
                }
            }
            say(Event::Show);
        }
    }
);

impl Target {
    /// The one target, made at the first call and kept.
    fn shared(mtm: MainThreadMarker) -> Retained<Self> {
        TARGET.with_borrow_mut(|target| {
            target
                .get_or_insert_with(|| {
                    let this = Self::alloc(mtm).set_ivars(());
                    // SAFETY: `init` of `NSObject`, on a fresh allocation.
                    let this: Retained<Self> = unsafe { msg_send![super(this), init] };
                    // The Dock icon reports to it from now on, also when
                    // the icon in the menu bar is taken away: without a
                    // handler a window in the Dock would stay there.
                    // SAFETY: the target answers `reopen:withReplyEvent:`
                    // with the two descriptors this passes, and lives as
                    // long as the app.
                    unsafe {
                        let manager = NSAppleEventManager::sharedAppleEventManager();
                        let _: () = msg_send![
                            &*manager,
                            setEventHandler: &*this,
                            andSelector: sel!(reopen:withReplyEvent:),
                            forEventClass: CORE_EVENT_CLASS,
                            andEventID: REOPEN_APPLICATION,
                        ];
                    }
                    this
                })
                .clone()
        })
    }
}

/// One row of the menu, which calls `action` on the target.
fn row(mtm: MainThreadMarker, target: &Target, label: &str, action: objc2::runtime::Sel) -> Retained<NSMenuItem> {
    // SAFETY: the target answers both actions with one argument, the
    // sender, and is kept for as long as the app runs.
    unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(label),
            Some(action),
            &NSString::new(),
        );
        item.setTarget(Some(target));
        item
    }
}

/// Put the icon in the menu bar. On the main thread.
fn show(mtm: MainThreadMarker, id: u64, icon_png: &[u8], say: Box<dyn Fn(Event)>) {
    let target = Target::shared(mtm);
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(AS_WIDE_AS_NEEDED);
    if let Some(button) = item.button(mtm) {
        match NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(icon_png)) {
            Some(image) => {
                image.setSize(NSSize::new(POINTS, POINTS));
                // A template: the menu bar colours it, dark on a light
                // bar and light on a dark one, from its opacity alone.
                image.setTemplate(true);
                button.setImage(Some(&image));
            }
            // Never without something to press.
            None => button.setTitle(&NSString::from_str("Plancia")),
        }
        button.setToolTip(Some(&NSString::from_str("Plancia")));
    }
    let menu = NSMenu::new(mtm);
    menu.addItem(&row(mtm, &target, SHOW, sel!(show:)));
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&row(mtm, &target, QUIT, sel!(quit:)));
    item.setMenu(Some(&menu));
    let before = SHOWN.replace(Some(Shown { id, item, say }));
    if let Some(before) = before {
        NSStatusBar::systemStatusBar().removeStatusItem(&before.item);
    }
    self::say(Event::Ready);
}

/// Takes the icon away when dropped.
pub struct Guard(u64);

impl Drop for Guard {
    fn drop(&mut self) {
        let id = self.0;
        DispatchQueue::main().exec_async(move || {
            let mine = SHOWN.with_borrow(|shown| shown.as_ref().is_some_and(|shown| shown.id == id));
            if mine && let Some(shown) = SHOWN.take() {
                NSStatusBar::systemStatusBar().removeStatusItem(&shown.item);
            }
        });
    }
}

/// Ask for the icon in the menu bar, drawn from `icon_png`, with `say`
/// told what happens on it; it is there once `say` hears
/// [`Event::Ready`], and until the guard is dropped.
pub fn install(icon_png: Vec<u8>, say: impl Fn(Event) + Send + 'static) -> Guard {
    let id = INSTALLS.fetch_add(1, Ordering::Relaxed);
    DispatchQueue::main().exec_async(move || {
        // The main queue runs on the main thread.
        if let Some(mtm) = MainThreadMarker::new() {
            show(mtm, id, &icon_png, Box::new(say));
        }
    });
    Guard(id)
}

/// A square picture of straight RGBA as a PNG file.
pub fn png(rgba: &[u8], side: u32) -> Option<Vec<u8>> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, side, side);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(file)
}
