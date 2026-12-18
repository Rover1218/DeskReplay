//! The one thing DeskReplay asks the internet for: a newer version of itself. Only its helper
//! for updates gets here, a process of its own, so recording never carries the weight of it.

use windows::Foundation::Uri;
use windows::Storage::Streams::{DataReader, InputStreamOptions};
use windows::Web::Http::Filters::{
    HttpBaseProtocolFilter, HttpCacheReadBehavior, HttpCacheWriteBehavior, HttpCookieUsageBehavior,
};
use windows::Web::Http::{HttpClient, HttpCompletionOption};
use windows::core::{HSTRING, Result};

/// All that is said about this PC: that DeskReplay asks.
const USER_AGENT: &str = "DeskReplay";
/// How much of an answer is read at a time.
const PIECE: u32 = 64 * 1024;

pub struct Net(HttpClient);

impl Net {
    /// COM must be ready on this thread. No cookies, no questions to the person, and nothing
    /// from or for Windows' cache: an old answer would hide a new version.
    pub fn new() -> Result<Self> {
        let filter = HttpBaseProtocolFilter::new()?;
        filter.SetAllowUI(false)?;
        filter.SetAutomaticDecompression(false)?;
        filter.SetCookieUsageBehavior(HttpCookieUsageBehavior::NoCookies)?;
        let cache = filter.CacheControl()?;
        cache.SetReadBehavior(HttpCacheReadBehavior::NoCache)?;
        cache.SetWriteBehavior(HttpCacheWriteBehavior::NoCache)?;
        let client = HttpClient::Create(&filter)?;
        client
            .DefaultRequestHeaders()?
            .UserAgent()?
            .TryParseAdd(&HSTRING::from(USER_AGENT))?;
        Ok(Self(client))
    }

    /// What lies at `url`; the error says in words why it did not come. More than `most` bytes
    /// are refused.
    pub fn get(&self, url: &str, most: u32) -> std::result::Result<Vec<u8>, String> {
        match self.ask(url, most) {
            Ok(Answer::All(data)) => Ok(data),
            Ok(Answer::Refused(status)) => Err(format!("the server says {status}")),
            Ok(Answer::TooLong) => Err(format!("more than {most} bytes")),
            Err(e) => Err(e.message().trim().to_string()),
        }
    }

    fn ask(&self, url: &str, most: u32) -> Result<Answer> {
        let url = Uri::CreateUri(&HSTRING::from(url))?;
        // Only the headers first: the rest is read below, a piece at a time.
        let option = HttpCompletionOption::ResponseHeadersRead;
        let answer = self.0.GetWithOptionAsync(&url, option)?.join()?;
        if !answer.IsSuccessStatusCode()? {
            return Ok(Answer::Refused(answer.StatusCode()?.0));
        }
        let content = answer.Content()?;
        let reader = DataReader::CreateDataReader(&content.ReadAsInputStreamAsync()?.join()?)?;
        reader.SetInputStreamOptions(InputStreamOptions::Partial)?;
        let next = || {
            let length = reader.LoadAsync(PIECE)?.join()?;
            let mut piece = vec![0u8; length as usize];
            reader.ReadBytes(&mut piece)?;
            Ok(piece)
        };
        Ok(match read_up_to(next, most as usize)? {
            Some(data) => Answer::All(data),
            None => Answer::TooLong,
        })
    }
}

enum Answer {
    All(Vec<u8>),
    /// With the status the server gave, such as 404.
    Refused(i32),
    TooLong,
}

/// The pieces `next` gives until an empty one. None as soon as they come to more than `most`
/// bytes; the rest is never read.
fn read_up_to(mut next: impl FnMut() -> Result<Vec<u8>>, most: usize) -> Result<Option<Vec<u8>>> {
    let mut all = Vec::new();
    loop {
        let piece = next()?;
        if piece.is_empty() {
            return Ok(Some(all));
        }
        if all.len() + piece.len() > most {
            return Ok(None);
        }
        all.extend_from_slice(&piece);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_that_is_too_long_is_given_up_without_reading_the_rest() {
        let mut asked = 0;
        let endless = || {
            asked += 1;
            Ok(vec![7u8; 4])
        };
        assert_eq!(read_up_to(endless, 10).unwrap(), None);
        assert_eq!(asked, 3, "it stopped at the piece that went over");
    }

    #[test]
    fn an_answer_that_just_fits_comes_whole() {
        let mut parts = vec![vec![1u8, 2], vec![3], vec![]].into_iter();
        let next = || Ok(parts.next().unwrap_or_default());
        assert_eq!(read_up_to(next, 3).unwrap(), Some(vec![1, 2, 3]));
    }
}
