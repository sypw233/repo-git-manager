use std::io::{self, Write};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyEventKind, MouseEventKind};
use ratatui::{backend::CrosstermBackend, Terminal};

use crate::app::App;

const BEGIN: &[u8] = b"\x1b[?2026h";
const END: &[u8] = b"\x1b[?2026l";

#[derive(Default)]
pub struct FrameStats {
    pub bytes: usize,
    pub synced: bool,
    pub render: Duration,
    pub output: Duration,
}

// The prefix is reserved before draw so an automatic small frame needs no copy.
fn send_frame(
    out: &mut impl Write,
    bytes: &mut Vec<u8>,
    sync: Option<bool>,
) -> io::Result<(usize, bool)> {
    let synced = sync.unwrap_or(bytes.len() - BEGIN.len() >= 1024);
    let frame = if synced {
        bytes.extend_from_slice(END);
        &bytes[..]
    } else {
        &bytes[BEGIN.len()..]
    };
    if let Err(err) = out.write_all(frame).and_then(|_| out.flush()) {
        if synced {
            let _ = out.write_all(END).and_then(|_| out.flush());
        }
        return Err(err);
    }
    Ok((frame.len(), synced))
}

fn continuous(ev: &Event) -> bool {
    match ev {
        Event::Resize(..) => true,
        Event::Mouse(m) => matches!(
            m.kind,
            MouseEventKind::Moved
                | MouseEventKind::Drag(_)
                | MouseEventKind::ScrollUp
                | MouseEventKind::ScrollDown
        ),
        _ => false,
    }
}

fn dispatch(app: &mut App, ev: Event) -> bool {
    match ev {
        Event::Key(key) if key.kind != KeyEventKind::Release => app.handle_key(key),
        Event::Mouse(mouse) => return app.handle_mouse(mouse),
        Event::Paste(text) => app.handle_paste(&text),
        Event::Resize(..) => {
            app.menu = None;
            app.hover = None;
            app.scroll_drag = None;
        }
        _ => return false,
    }
    true
}

pub fn run(app: &mut App, out: &mut impl Write) -> io::Result<()> {
    // Crossterm flushes on cursor changes. Keep these inside the same frame as the diff.
    let mut terminal = Terminal::new(CrosstermBackend::new(Vec::with_capacity(32768)))?;
    let mut first = true;
    let mut dirty = true;
    let mut pending = None;
    let mut last_draw = Instant::now();
    while !app.quit {
        dirty |= app.tick();
        if dirty {
            last_draw = Instant::now();
            let buf = terminal.backend_mut().writer_mut();
            buf.clear();
            buf.extend_from_slice(BEGIN);
            if first {
                terminal.clear()?;
                first = false;
            }
            terminal.draw(|frame| app.render(frame))?;
            let render = last_draw.elapsed();
            let start = Instant::now();
            let (bytes, synced) = send_frame(
                out,
                terminal.backend_mut().writer_mut(),
                app.config.sync_output,
            )?;
            if !app.diagnostics {
                app.last_frame = FrameStats {
                    bytes,
                    synced,
                    render,
                    output: start.elapsed(),
                };
            }
            dirty = false;
        }
        let mut ev = if let Some(ev) = pending.take() {
            ev
        } else if event::poll(Duration::from_millis(80))? {
            event::read()?
        } else {
            continue;
        };
        let interval =
            Duration::from_secs_f64(1.0 / if app.config.low_bandwidth { 30.0 } else { 60.0 });
        while continuous(&ev) && last_draw.elapsed() < interval {
            if !event::poll(interval.saturating_sub(last_draw.elapsed()))? {
                break;
            }
            let next = event::read()?;
            // Clicks and keys must see the hit regions after scrolling or resizing.
            if !continuous(&next) {
                pending = Some(next);
                break;
            }
            let replaced = match (&ev, &next) {
                (Event::Resize(..), Event::Resize(..)) => true,
                (Event::Mouse(a), Event::Mouse(b)) => {
                    a.kind == b.kind
                        && (a.kind == MouseEventKind::Moved
                            || (matches!(a.kind, MouseEventKind::Drag(_))
                                && app.scroll_drag.is_some()))
                }
                _ => false,
            };
            if !replaced {
                dirty |= dispatch(app, ev);
            }
            ev = next;
        }
        dirty |= dispatch(app, ev);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_threshold_and_manual_modes_preserve_payload() {
        for (size, mode, expected) in [
            (1023, None, false),
            (1024, None, true),
            (1, Some(true), true),
            (2048, Some(false), false),
        ] {
            let payload = vec![b'x'; size];
            let mut bytes = [BEGIN, &payload].concat();
            let mut output = Vec::new();
            let (count, synced) = send_frame(&mut output, &mut bytes, mode).unwrap();
            assert_eq!(count, output.len());
            assert_eq!(synced, expected);
            assert_eq!(
                output,
                if expected {
                    [BEGIN, &payload, END].concat()
                } else {
                    payload
                }
            );
        }
    }

    #[test]
    fn partial_write_failure_attempts_to_end_sync() {
        #[derive(Default)]
        struct InterruptedFrame(Vec<u8>, bool);
        impl Write for InterruptedFrame {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                if !self.0.is_empty() && !self.1 {
                    self.1 = true;
                    return Err(io::Error::other("write failed"));
                }
                let n = BEGIN.len().min(data.len());
                self.0.extend_from_slice(&data[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut out = InterruptedFrame::default();
        assert!(send_frame(&mut out, &mut [BEGIN, b"frame"].concat(), Some(true)).is_err());
        assert_eq!(out.0, [BEGIN, END].concat());
    }
}
