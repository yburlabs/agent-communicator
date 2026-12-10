//! The port through which the voice input and the note taker tell the feed
//! what they do. They run on their own threads, and the feed lives on the
//! main thread, so each happening goes there through the main queue.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dispatch2::DispatchQueue;
use notes_feed::Change;
use notes_feed_contract::{ActivitySink, Happening};

use super::panel::Feed;

/// The code that hears each happening and its change.
pub(crate) type OnChange = Box<dyn Fn(&Happening, &Change)>;

/// What a feed hears, and the code that hears the change after it.
type Listener = (Weak<Feed>, Rc<dyn Fn(&Happening, &Change)>);

thread_local! {
    /// The feeds on the main thread, by the number of their sink.
    static FEEDS: RefCell<HashMap<u64, Listener>> = RefCell::new(HashMap::new());
}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// A sink that sends each happening to the feed of its number.
#[derive(Debug)]
struct MainSink {
    id: u64,
}

impl ActivitySink for MainSink {
    fn tell(&self, happening: Happening) {
        let id = self.id;
        DispatchQueue::main().exec_async(move || deliver(id, &happening));
    }
}

/// Runs on the main thread: the feed shows the happening, then the
/// listener hears it. A feed that is gone hears nothing.
fn deliver(id: u64, happening: &Happening) {
    let found = FEEDS.with(|feeds| {
        let mut feeds = feeds.borrow_mut();
        let found = feeds
            .get(&id)
            .and_then(|(feed, hook)| Some((feed.upgrade()?, Rc::clone(hook))));
        if found.is_none() {
            feeds.remove(&id);
        }
        found
    });
    if let Some((feed, hook)) = found {
        let change = feed.tell(happening);
        hook(happening, &change);
    }
}

/// Makes a sink for `feed`. Call it on the main thread.
pub(crate) fn register(feed: &Rc<Feed>, on_change: OnChange) -> Arc<dyn ActivitySink> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    FEEDS.with(|feeds| {
        feeds
            .borrow_mut()
            .insert(id, (Rc::downgrade(feed), Rc::from(on_change)));
    });
    Arc::new(MainSink { id })
}
