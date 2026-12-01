//! Describing contained panics. A panic's payload carries its message but
//! not where it happened; [`install_hook`] records both for the thread that
//! panicked, so a contained panic can be logged with its place in the code.

use std::any::Any;
use std::cell::RefCell;
use std::sync::Once;

thread_local! {
    static LAST: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Records each panic's message and location for [`describe`], then runs
/// the hook that was there before. Safe to call more than once.
pub fn install_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let place = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
            let text = format!("{}{place}", payload_text(info.payload()));
            // A hook must not panic; try_with fails quietly while the thread ends.
            let _ = LAST.try_with(|last| last.replace(Some(text)));
            previous(info);
        }));
    });
}

/// The contained panic's message, with its location when the hook saw it.
/// Call on the thread that caught the panic, right after catching it.
pub fn describe(payload: &(dyn Any + Send)) -> String {
    LAST.try_with(|last| last.borrow_mut().take()).ok().flatten().unwrap_or_else(|| payload_text(payload).to_owned())
}

fn payload_text(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}
