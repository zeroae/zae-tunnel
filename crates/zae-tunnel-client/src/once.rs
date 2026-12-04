//! What is done once, for all who want it.

use std::{
    collections::HashMap,
    future::Future,
    hash::Hash,
    sync::{Mutex, PoisonError},
};

use tokio::sync::watch;

use crate::Error;

/// What came of it, once it is done.
type Outcome<T> = watch::Receiver<Option<Result<T, Error>>>;

/// What there is of each key, or is being made of it.
pub(crate) struct Once<K, T>(Mutex<HashMap<K, Outcome<T>>>);

impl<K, T> Default for Once<K, T> {
    fn default() -> Once<K, T> {
        Once(Mutex::default())
    }
}

impl<K: Eq + Hash, T: Clone + Send + Sync + 'static> Once<K, T> {
    /// What there is of a key, as long as it `holds`. Otherwise it is made, once for all
    /// who ask meanwhile, who have what came of it: if that is an error, the next to ask
    /// has it made again. It is made to the end, also for someone who does not wait.
    pub(crate) async fn get<F>(
        &self,
        key: K,
        holds: impl Fn(&T) -> bool,
        make: impl FnOnce() -> F,
    ) -> Result<T, Error>
    where
        F: Future<Output = Result<T, Error>> + Send + 'static,
    {
        let mut outcome = {
            let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let known = all.get(&key).filter(|known| match &*known.borrow() {
                // Whoever makes it may have gone with its runtime.
                None => known.has_changed().is_ok(),
                Some(Ok(there)) => holds(there),
                Some(Err(_)) => false,
            });
            match known {
                Some(known) => known.clone(),
                None => {
                    all.retain(|_, known| !matches!(&*known.borrow(), Some(Err(_))));
                    let (tell, outcome) = watch::channel(None);
                    let making = make();
                    tokio::spawn(async move { tell.send_replace(Some(making.await)) });
                    all.insert(key, outcome.clone());
                    outcome
                }
            }
        };
        let done = outcome.wait_for(Option::is_some).await;
        match done.as_deref() {
            Ok(Some(outcome)) => outcome.clone(),
            Ok(None) | Err(_) => Err(Error::SessionLost("the program stopped it".into())),
        }
    }
}
