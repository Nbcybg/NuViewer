//! The words of the NuTasks window, the tray hint and the notification: no Windows calls, so they can be tested.

use nv_core::jobs::{Counts, Queue, State};
use std::path::Path;
use std::time::Duration;

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// "0:07", "12:30", "1:02:03".
pub fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// How long the rest may take, from the pictures made so far. None until one is done. Only a guess: pictures differ.
pub fn time_left(spent: Duration, made: usize, open: usize, on_current: Duration) -> Option<Duration> {
    if made == 0 || open == 0 {
        return None;
    }
    let each = spent / made as u32;
    Some((each * open as u32).saturating_sub(on_current))
}

/// One line of the list.
#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub batch: u64,
    pub index: usize,
    pub text: String,
}

/// `permille` is how far the picture in hand is (0 = not known).
pub fn rows(q: &Queue, on_current: Duration, permille: u32) -> Vec<Row> {
    let mut out = Vec::new();
    for b in &q.batches {
        for (index, item) in b.items.iter().enumerate() {
            let what = match &item.state {
                State::Waiting => "waiting".to_string(),
                State::Running if permille > 0 => format!("working {}  \u{b7}  {}%", clock(on_current), permille / 10),
                State::Running => format!("working {}", clock(on_current)),
                State::Done(made) => format!("done \u{2192} {}", name(made)),
                State::Failed(why) => format!("FAILED: {why}"),
                State::Cancelled => "cancelled".to_string(),
            };
            out.push(Row { batch: b.id, index, text: format!("{}   [{}]   {what}", name(&item.path), b.task.describe()) });
        }
    }
    out
}

/// Percent of the pictures that are over.
pub fn percent(c: Counts) -> usize {
    if c.total() == 0 {
        0
    } else {
        c.finished() * 100 / c.total()
    }
}

/// The first line of the window.
pub fn headline(q: &Queue) -> String {
    let c = q.counts();
    if c.total() == 0 {
        return "Nothing to do".to_string();
    }
    if q.paused && c.open() > 0 {
        let why = if q.pause_reason.is_empty() { "No new picture is started until Resume.".to_string() } else { q.pause_reason.clone() };
        return format!("Paused \u{2014} {} of {}. {why}", c.finished(), c.total());
    }
    if c.open() > 0 {
        format!("Working \u{2014} {} of {} ({}%)", c.finished(), c.total(), percent(c))
    } else {
        format!("Finished \u{2014} {}", c.summary())
    }
}

/// The notification when the queue stopped itself: a full disk, or an AI engine that can't work. Returns the title and
/// the text (the reason comes from `Queue::pause_reason`).
pub fn paused_notice(reason: &str) -> (String, String) {
    ("NuTasks paused".to_string(), format!("{reason} Click here to open the list."))
}

/// The hint over the tray icon (Windows shows at most 127 characters).
pub fn tray_hint(q: &Queue) -> String {
    let c = q.counts();
    let text = if c.total() == 0 {
        "NuTasks: nothing to do".to_string()
    } else if c.open() == 0 {
        format!("NuTasks: finished, {}", c.summary())
    } else {
        format!("NuTasks: {} of {} ({}%){}", c.finished(), c.total(), percent(c), if q.paused { ", paused" } else { "" })
    };
    text.chars().take(127).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_core::upscale::{Failure, Spec};

    #[test]
    fn times_read_like_a_clock_and_the_guess_waits_for_a_first_picture() {
        assert_eq!(clock(Duration::from_secs(7)), "0:07");
        assert_eq!(clock(Duration::from_secs(750)), "12:30");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
        let s = Duration::from_secs;
        assert_eq!(time_left(s(0), 0, 5, s(0)), None);
        assert_eq!(time_left(s(20), 2, 3, s(4)), Some(s(26)));
        assert_eq!(time_left(s(20), 2, 1, s(99)), Some(s(0)), "a slow picture never makes it negative");
        assert_eq!(time_left(s(20), 2, 0, s(0)), None);
    }

    #[test]
    fn the_window_and_the_hint_say_where_the_work_is() {
        let mut q = Queue::default();
        assert_eq!(headline(&q), "Nothing to do");
        q.add(Spec::default(), vec!["C:\\a\\one.jpg".into(), "C:\\a\\two.jpg".into()]);
        let w = q.start_next().unwrap();
        assert_eq!(headline(&q), "Working \u{2014} 0 of 2 (0%)");
        assert!(rows(&q, Duration::from_secs(3), 0)[0].text.ends_with("working 0:03"));
        assert!(rows(&q, Duration::from_secs(3), 425)[0].text.ends_with("working 0:03  \u{b7}  42%"));
        q.finish(w.batch, w.index, Err(Failure::Picture("damaged".into())));
        assert_eq!(tray_hint(&q), "NuTasks: 1 of 2 (50%)");
        assert!(rows(&q, Duration::ZERO, 0)[0].text.contains("FAILED: damaged"));
        q.pause();
        assert!(headline(&q).starts_with("Paused \u{2014} 1 of 2."));
        assert_eq!(paused_notice("The disk is full.").0, "NuTasks paused");
        assert!(paused_notice("The disk is full.").1.contains("The disk is full."));
        let _ = q.resume();
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Ok("C:\\a\\two_x2.jpg".into()));
        assert_eq!(headline(&q), "Finished \u{2014} 1 done, 1 failed");
        assert!(rows(&q, Duration::ZERO, 0)[1].text.ends_with("done \u{2192} two_x2.jpg"));
    }
}
