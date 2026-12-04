//! What is done once, for all who want it.

use std::{
    collections::HashMap,
    future::Future,
    hash::Hash,
    sync::{Mutex, PoisonError},
};

use tokio::sync::watch;

/// What came of it, once it is done.
type Outcome<T, E> = watch::Receiver<Option<Result<T, E>>>;

/// What there is of each key, or is being made of it.
pub(crate) struct Once<K, T, E>(Mutex<HashMap<K, Outcome<T, E>>>);

impl<K, T, E> Default for Once<K, T, E> {
    fn default() -> Once<K, T, E> {
        Once(Mutex::default())
    }
}

impl<K, T, E> Once<K, T, E>
where
    K: Eq + Hash,
    T: Clone + Send + Sync + 'static,
    E: Clone + Send + Sync + 'static,
{
    /// What there is of a key, as long as it `holds`. Otherwise it is made, once for all
    /// who ask meanwhile, who have what came of it: if that is an error, the next to ask
    /// has it made again. It is made to the end, also for someone who does not wait.
    /// `None` is where the program stopped it.
    pub(crate) async fn get<F>(
        &self,
        key: K,
        holds: impl Fn(&T) -> bool,
        make: impl FnOnce() -> F,
    ) -> Option<Result<T, E>>
    where
        F: Future<Output = Result<T, E>> + Send + 'static,
    {
        let mut outcome = {
            let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let there = |known: &Outcome<T, E>| match &*known.borrow() {
                // Whoever makes it may have gone with its runtime.
                None => known.has_changed().is_ok(),
                Some(Ok(there)) => holds(there),
                Some(Err(_)) => false,
            };
            match all.get(&key).filter(|known| there(known)) {
                Some(known) => known.clone(),
                None => {
                    // What is no more is kept for nobody.
                    all.retain(|_, known| there(known));
                    let (tell, outcome) = watch::channel(None);
                    let making = make();
                    tokio::spawn(async move { tell.send_replace(Some(making.await)) });
                    all.insert(key, outcome.clone());
                    outcome
                }
            }
        };
        let done = outcome.wait_for(Option::is_some).await;
        done.ok()?.clone()
    }
}
