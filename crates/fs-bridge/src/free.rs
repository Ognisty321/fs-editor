//! Memory given back away from the thread that lets go of it.
//!
//! A heavily typeset script is hundreds of thousands of lines of several allocations each: a
//! quarter of a second to free (155 MB of lines), and libass's copy of it a good part of that
//! again. The window's thread lets go of such things when a tab closes, when another file is
//! opened in it and when an edit replaces the script the video draws. It hands them to a
//! thread that does nothing else, and goes on.

use std::sync::{OnceLock, mpsc};

use fs_core::{Document, SectionKind};

/// A script of this many lines is not freed where it is let go of.
pub(crate) const APART_LINES: usize = 20_000;

type Freed = Box<dyn Send>;

/// Frees `what` on the thread kept for that; where there is none, here.
pub(crate) fn apart<T: Send + 'static>(what: T) {
    static QUEUE: OnceLock<Option<mpsc::Sender<Freed>>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (queue, freed) = mpsc::channel::<Freed>();
        let thread = std::thread::Builder::new().name("fsed-free".into());
        let started = thread.spawn(move || freed.into_iter().for_each(drop));
        started.is_ok().then_some(queue)
    });
    if let Some(queue) = queue {
        // one the thread does not take comes back in the error, and is freed with it
        let _ = queue.send(Box::new(what));
    }
}

/// Lets go of a document: apart, when it is a script of many lines whose lines nothing else
/// holds. One that shares them with the session or an undo step is let go of by counting down.
pub(crate) fn document(doc: Document) {
    let lines = doc.sections.iter().find(|s| s.kind == SectionKind::Events);
    let alone = lines.is_some_and(|s| std::sync::Arc::strong_count(s) == 1);
    if alone && doc.event_count() >= APART_LINES {
        apart(doc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// What is handed over is freed, by another thread, and a script others hold stays whole.
    #[test]
    fn what_is_handed_over_is_freed_elsewhere() {
        struct Tells(mpsc::Sender<std::thread::ThreadId>);
        impl Drop for Tells {
            fn drop(&mut self) {
                let _ = self.0.send(std::thread::current().id());
            }
        }
        let (tell, told) = mpsc::channel();
        apart(Tells(tell.clone()));
        apart(Tells(tell));
        let wait = std::time::Duration::from_secs(30);
        for _ in 0..2 {
            assert_ne!(
                told.recv_timeout(wait).unwrap(),
                std::thread::current().id()
            );
        }

        let mut text = String::from("[Script Info]\nScriptType: v4.00+\n\n[Events]\n");
        for _ in 0..APART_LINES {
            text.push_str("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n");
        }
        let doc = Document::parse(&text);
        let line = doc.events()[0].clone();
        // shared with `doc`: nothing is freed; alone: its lines go, all but the one held here
        document(doc.clone());
        assert_eq!(Arc::strong_count(&line), 2);
        document(doc);
        let until = std::time::Instant::now() + wait;
        while Arc::strong_count(&line) > 1 && std::time::Instant::now() < until {
            std::thread::yield_now();
        }
        assert_eq!(Arc::strong_count(&line), 1);
    }
}
