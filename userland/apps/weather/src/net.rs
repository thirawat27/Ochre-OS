//! Asks the service, in threads of its own. It gets the words that the user looks up and the place
//! of a city that the user keeps, and nothing else.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use alovira::tr;
use rt::http::{Error, Request, shared};

use crate::data::{City, FORECAST, Forecast, MOST_BYTES, PLACES, forecast_address, read_cities, search_address};

/// Where the services are.
#[derive(Clone)]
pub struct Servers {
    pub forecast: String,
    pub places: String,
}

impl Default for Servers {
    fn default() -> Self {
        Self { forecast: FORECAST.into(), places: PLACES.into() }
    }
}

fn get(address: &str) -> Result<String, String> {
    let r = shared().send(&Request { limit: MOST_BYTES, ..Request::get(address) }).map_err(|e| match e {
        Error::Net(_) => tr("There is no connection to the weather service.").to_owned(),
        e => format!("{} ({e})", tr("The weather service did not answer as it should.")),
    })?;
    // A refusal says why, in JSON as well.
    if r.status != 200 && r.status != 400 {
        return Err(format!("{} ({})", tr("The weather service did not answer as it should."), r.status));
    }
    String::from_utf8(r.body).map_err(|_| tr("The weather service did not answer as it should.").into())
}

fn odd(e: String) -> String {
    format!("{} ({e})", tr("The weather service did not answer as it should."))
}

pub fn search(s: &Servers, words: &str) -> Result<Vec<City>, String> {
    read_cities(get(&search_address(&s.places, words))?).map_err(odd)
}

/// The forecast, and the answer to keep.
pub fn forecast(s: &Servers, city: &City) -> Result<(Forecast, String), String> {
    let answer = get(&forecast_address(&s.forecast, city))?;
    Ok((Forecast::read(answer.clone(), now()).map_err(odd)?, answer))
}

/// Seconds since 1970.
pub fn now() -> u64 {
    rt::time::now_ms() / 1000
}

/// Something that a thread does.
pub struct Job<T>(Receiver<T>);

impl<T: Send + 'static> Job<T> {
    pub fn start(work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (to, news) = channel();
        let wake = alovira::waker();
        std::thread::spawn(move || {
            _ = to.send(work());
            wake.wake();
        });
        Self(news)
    }

    /// What came of it, or `Err` as long as the thread is at it. A thread that failed gives nothing.
    pub fn take(&self) -> Result<Option<T>, ()> {
        match self.0.try_recv() {
            Ok(t) => Ok(Some(t)),
            Err(TryRecvError::Empty) => Err(()),
            Err(TryRecvError::Disconnected) => Ok(None),
        }
    }
}
