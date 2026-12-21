//! AppKit menu items forward the same command identities used by the egui ribbon.
use super::commands::{Command, CommandItem, GROUPS, SETTINGS};
use eframe::egui;
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{define_class, msg_send, sel, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
use objc2_foundation::{MainThreadMarker, NSObject, NSString};
use std::cell::RefCell;

thread_local! {
    static STATE: RefCell<Option<MenuState>> = const { RefCell::new(None) };
    static PENDING: RefCell<Vec<Command>> = const { RefCell::new(Vec::new()) };
}

// The target is retained as long as the menu items exist. AppKit delivers actions
// on the main thread; the callback posts a command and requests an egui repaint.
define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct CommandTarget;
    impl CommandTarget {
        #[unsafe(method(mediaLabelCommand:))]
        fn command(&self, item: &NSMenuItem) {
            STATE.with(|state| {
                if let Some(state) = state.borrow().as_ref() {
                    if let Some((command, _)) = state.items.get(item.tag() as usize) {
                        PENDING.with(|pending| pending.borrow_mut().push(*command));
                        state.ctx.request_repaint();
                    }
                }
            });
        }
    }
);

struct MenuState {
    _target: Retained<CommandTarget>,
    items: Vec<(Command, Retained<NSMenuItem>)>,
    ctx: egui::Context,
}

fn menu_item(
    mtm: MainThreadMarker,
    title: &str,
    action: Option<Sel>,
    shortcut: &str,
) -> Retained<NSMenuItem> {
    // All selectors are either native AppKit standard actions or the typed target above.
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str(title),
            action,
            &NSString::from_str(shortcut),
        )
    }
}

fn append_command(mtm: MainThreadMarker, state: &mut MenuState, item: CommandItem, menu: &NSMenu) {
    let native = menu_item(
        mtm,
        item.label,
        Some(sel!(mediaLabelCommand:)),
        item.shortcut,
    );
    native.setTag(state.items.len() as isize);
    // AppKit stores this target weakly. MenuState owns it for the whole menu lifetime.
    unsafe { native.setTarget(Some(state._target.as_ref())) };
    menu.addItem(&native);
    state.items.push((item.command, native));
}

fn install(ctx: &egui::Context, mtm: MainThreadMarker) -> Option<MenuState> {
    let app = NSApplication::sharedApplication(mtm);
    let bar = app.mainMenu()?;
    let main = bar.itemAtIndex(0)?.submenu()?;
    let target: Retained<CommandTarget> = unsafe { msg_send![CommandTarget::alloc(mtm), init] };
    let mut state = MenuState {
        _target: target,
        items: Vec::new(),
        ctx: ctx.clone(),
    };
    // Keep standard About, Services, Hide and Quit menu entries created by winit.
    let settings = menu_item(
        mtm,
        SETTINGS.label,
        Some(sel!(mediaLabelCommand:)),
        SETTINGS.shortcut,
    );
    settings.setTag(0);
    unsafe { settings.setTarget(Some(state._target.as_ref())) };
    main.insertItem_atIndex(&settings, 1);
    state.items.push((SETTINGS.command, settings));
    for (label, entries) in GROUPS {
        let menu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str(label));
        menu.setAutoenablesItems(false);
        for entry in *entries {
            append_command(mtm, &mut state, *entry, &menu);
        }
        let heading = menu_item(mtm, label, None, "");
        heading.setSubmenu(Some(&menu));
        bar.addItem(&heading);
    }
    // Standard native responder actions; preserve OS text editing and window controls.
    for (name, items) in [
        (
            "Edit",
            &[
                ("Undo", sel!(undo:), "z"),
                ("Cut", sel!(cut:), "x"),
                ("Copy", sel!(copy:), "c"),
                ("Paste", sel!(paste:), "v"),
                ("Select All", sel!(selectAll:), "a"),
            ][..],
        ),
        (
            "Window",
            &[
                ("Minimize", sel!(performMiniaturize:), "m"),
                ("Zoom", sel!(performZoom:), ""),
                ("Bring All to Front", sel!(arrangeInFront:), ""),
            ][..],
        ),
    ] {
        let menu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str(name));
        for (label, action, key) in items {
            menu.addItem(&menu_item(mtm, label, Some(*action), key));
        }
        let heading = menu_item(mtm, name, None, "");
        heading.setSubmenu(Some(&menu));
        bar.insertItem_atIndex(
            &heading,
            if name == "Edit" {
                2
            } else {
                bar.numberOfItems() - 1
            },
        );
        if name == "Window" {
            app.setWindowsMenu(Some(&menu));
        }
    }
    Some(state)
}

pub fn poll(ctx: &egui::Context, enabled: impl Fn(Command) -> bool) -> Vec<Command> {
    if let Some(mtm) = MainThreadMarker::new() {
        STATE.with(|slot| {
            let mut state = slot.borrow_mut();
            if state.is_none() {
                *state = install(ctx, mtm);
            }
            if let Some(state) = state.as_ref() {
                for (command, item) in &state.items {
                    item.setEnabled(enabled(*command));
                }
            }
        });
    }
    PENDING.with(|pending| {
        pending
            .borrow_mut()
            .drain(..)
            .filter(|command| enabled(*command))
            .collect()
    })
}
