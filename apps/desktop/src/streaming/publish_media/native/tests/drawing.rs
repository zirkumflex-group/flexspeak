//! Drawing on a share, over a real connection inside this computer.

use super::*;
use crate::streaming::draw::{Lets, Point, Terms};

fn canvas(offered: bool) -> Arc<Canvas> {
    let canvas = Canvas::new(
        Lets {
            offered,
            open: true,
        },
        false,
    );
    let key = PeerKey {
        client: 7,
        serial: 1,
    };
    canvas.expect(key, "Peter");
    canvas
}

impl Pair {
    /// What the share's own loop does with what waits for its viewers.
    fn pass_on(&self, canvas: &Canvas) {
        for out in canvas.take() {
            if let Some(channels) = &self.sender.drawing {
                channels.send(&out.marks, &out.pointer);
            }
        }
    }

    /// Has both ends do their part until `done`, and says how long that took.
    async fn until(&mut self, canvas: &Canvas, done: impl Fn(&Self) -> bool) -> Result<Duration> {
        let start = Instant::now();
        while !done(self) {
            ensure!(start.elapsed() < Duration::from_secs(5), "It never came");
            self.pass_on(canvas);
            self.drain()?;
            tokio::time::sleep(Duration::from_micros(200)).await;
        }
        Ok(start.elapsed())
    }

    fn terms(&self) -> Option<Terms> {
        self.surface.sheet().terms()
    }
}

/// How many sections a description has, and whether one of them is for drawings.
fn sections(sdp: &str) -> (usize, bool) {
    let mut sections = sdp.lines().filter(|line| line.starts_with("m="));
    let count = sections.clone().count();
    (
        count,
        sections.any(|line| line.starts_with("m=application")),
    )
}

#[tokio::test]
#[ignore = "Native UDP integration inside this computer; no capture or server"]
async fn what_a_viewer_draws_arrives_and_the_answers_come_back() -> Result<()> {
    let factory = test_factory();
    let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
    let quality = Quality::default();
    let canvas = canvas(true);
    let drawn = Drawn {
        canvas: canvas.clone(),
        knows: true,
    };
    let mut pair =
        Pair::join_drawn(&factory, &audio, quality, (false, true), None, Some(drawn)).await?;
    assert_eq!(sections(&pair.offer), (2, false), "as everybody knows it");
    assert_eq!(pair.offer.matches("a=x-flexspeak-draw:").count(), 1);
    assert_eq!(sections(&pair.answer), (3, true));
    // Not even their app has to have drawing on, and it can be switched on later.
    assert_eq!(pair.terms(), None);
    pair.surface.sheet().set(true, None);
    let hello = pair.until(&canvas, |pair| pair.terms().is_some()).await?;
    assert!(pair.terms().unwrap().open);

    let place = |n: usize| Point::new(n as f32 / 300.0, 0.5);
    let sheet = pair.surface.clone();
    let sheet = sheet.sheet();
    sheet.begin_line(place(0), false);
    let first = pair.until(&canvas, |_| canvas.has_marks()).await?;
    // A mouse that says a thousand times a second where it is.
    let mut tick = tokio::time::interval(Duration::from_millis(1));
    for n in 1..300 {
        tick.tick().await;
        sheet.line_to(place(n), [1920.0, 1080.0]);
        pair.pass_on(&canvas);
    }
    sheet.end_line();
    let points = || {
        let shown = canvas.look(Instant::now());
        match &shown.marks[..] {
            [mark] => match &mark.kind {
                crate::streaming::draw::Kind::Line { points, done, .. } => (points.len(), *done),
                _ => (0, false),
            },
            _ => (0, false),
        }
    };
    let whole = pair.until(&canvas, |_| points() == (300, true)).await?;
    sheet.point(place(7));
    let at = || {
        let shown = canvas.look(Instant::now());
        shown.pointers.first().map(|p| p.pointer.at)
    };
    let pointer = pair.until(&canvas, |_| at() == Some(place(7))).await?;
    canvas.clear();
    let cleared = pair
        .until(&canvas, |pair| !pair.surface.sheet().has_mine())
        .await?;
    println!(
        "Drawing: told {hello:?} after asking, a line began after {first:?}, was whole {whole:?} after its end, the pointer came after {pointer:?}, cleared after {cleared:?}; offer {} bytes, answer {} bytes",
        pair.offer.len(),
        pair.answer.len(),
    );
    Ok(())
}

/// The sharer's own way to draw is nobody else's business: an app that doesn't know of it, or
/// a share without it, connects and plays as ever.
#[tokio::test]
#[ignore = "Native UDP integration inside this computer; no capture or server"]
async fn a_viewer_whose_app_cannot_draw_watches_as_ever() -> Result<()> {
    let factory = test_factory();
    let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
    let quality = Quality::default();
    for drawn in [
        None,
        Some(Drawn {
            canvas: canvas(true),
            knows: false,
        }),
    ] {
        let offered = drawn.is_some();
        let mut pair = Pair::join_drawn(
            &factory,
            &audio,
            quality,
            (false, true),
            None,
            drawn.clone(),
        )
        .await?;
        pair.surface.sheet().set(true, None);
        assert_eq!(sections(&pair.offer), (2, false));
        assert_eq!(pair.offer.contains("x-flexspeak"), offered);
        assert_eq!(sections(&pair.answer), (2, false));
        let start = Instant::now();
        let mut pictures = 0;
        while pictures < 5 {
            ensure!(
                start.elapsed() < Duration::from_secs(10),
                "No picture came, drawing offered: {offered}"
            );
            let shift = start.elapsed().as_millis() as usize / 10;
            let mut frame = VideoFrame::new(VideoRotation::VideoRotation0, noise(320, 180, shift));
            frame.timestamp_us = start.elapsed().as_micros() as i64;
            pair.sender.video.capture_frame(&frame);
            tokio::time::sleep(Duration::from_millis(20)).await;
            pair.drain()?;
            pictures += usize::from(pair.surface.take().is_some());
        }
        ensure!(pair.terms().is_none());
        println!("Watched as ever, drawing offered: {offered}");
    }
    Ok(())
}
