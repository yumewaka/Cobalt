//! ホワイトボード（S-10-3, C-10-12・E-10-14・E-10-15）.
//!
//! Drawing travels over the media server's data channel and cobalt never sees
//! it (`design/09_runtime_spec.md` §6.7). Nothing is stored on the server, so
//! the board exists only in the browsers of the people in the room — which
//! decides the two awkward parts of this file.
//!
//! **Somebody has to catch a latecomer up.** A person who joins after drawing
//! has happened would otherwise face a blank board while everyone else sees
//! marks. There is no server to ask, so one of the participants answers, and
//! which one is settled by a rule every browser can work out alone
//! ([`who_answers`]) rather than by asking — asking needs the very
//! coordination that is missing.
//!
//! **Opening it is a shared act.** E-10-14 says the board appears for
//! everyone, so the open state travels too rather than being a local view.

// 動かすのはブラウザ側だけだが、規則は両方で試験する——そこが考えどころなので。
#![cfg_attr(
    not(feature = "hydrate"),
    allow(dead_code, reason = "ブラウザ側からのみ呼ぶ")
)]

use serde::{Deserialize, Serialize};

/// One continuous mark, from pressing to lifting.
///
/// Sent whole when the pointer lifts rather than point by point: a message per
/// point would flood the channel, and a mark only means something finished.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    /// Alternating x and y, each 0.0–1.0 of the board's width and height.
    ///
    /// Relative on purpose. Participants have different window sizes, and a
    /// mark drawn in the corner of a small window belongs in the corner of a
    /// large one.
    pub points: Vec<f64>,
    pub color: String,
    pub width: f64,
}

impl Stroke {
    /// Whether there is anything to draw.
    #[must_use]
    pub fn is_drawable(&self) -> bool {
        // 対にならない座標は捨てる。届いたものを疑わずに描くと崩れる。
        self.points.len() >= 4 && self.points.len().is_multiple_of(2)
    }
}

/// What one participant says to the others.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Message {
    /// Show the board for everyone (E-10-14).
    Open,
    /// Hide it for everyone.
    Close,
    /// One finished mark (E-10-15).
    Draw { stroke: Stroke },
    /// Wipe it for everyone.
    Clear,
    /// "I have just arrived and have nothing" — asked once on joining.
    Hello,
    /// The answer to a `Hello`: what the board looks like so far.
    Sync { open: bool, strokes: Vec<Stroke> },
}

impl Message {
    /// Read a message off the wire.
    ///
    /// Anything unreadable is ignored rather than raised: the channel is
    /// shared, and a message this version does not know is not an error.
    #[must_use]
    pub fn read(payload: &str) -> Option<Self> {
        serde_json::from_str(payload).ok()
    }

    /// Write a message for the wire.
    #[must_use]
    pub fn write(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The board as one browser understands it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Board {
    pub open: bool,
    pub strokes: Vec<Stroke>,
}

/// The most marks one board keeps.
///
/// A limit exists because catching a latecomer up means sending the lot, and
/// an unbounded board eventually cannot be sent at all. Old marks fall off the
/// front, which is gentler than refusing to draw.
pub const STROKE_LIMIT: usize = 500;

impl Board {
    /// Fold in what somebody said.
    pub fn apply(&mut self, message: Message) {
        match message {
            Message::Open => self.open = true,
            Message::Close => self.open = false,
            Message::Draw { stroke } => {
                if stroke.is_drawable() {
                    self.strokes.push(stroke);
                    if self.strokes.len() > STROKE_LIMIT {
                        self.strokes.remove(0);
                    }
                }
            }
            Message::Clear => self.strokes.clear(),
            Message::Sync { open, strokes } => {
                // 追いつきは差分ではなく丸ごと。途中から入った側には
                // 比べる元が無いので、差分は意味を持たない。
                self.open = open;
                self.strokes = strokes.into_iter().filter(Stroke::is_drawable).collect();
            }
            // 自分が新参ではないときの Hello は、答える側の判断で扱う。
            Message::Hello => {}
        }
    }

    /// What to send to catch somebody up.
    #[must_use]
    pub fn as_sync(&self) -> Message {
        Message::Sync {
            open: self.open,
            strokes: self.strokes.clone(),
        }
    }
}

/// Which participant answers a newcomer's `Hello`.
///
/// Every browser works this out from the same list and reaches the same
/// answer, so exactly one reply is sent. Replying by whoever feels like it
/// would give the newcomer as many copies as there are people in the room.
///
/// The rule is simply the smallest identity among those already present. It
/// needs no negotiation and no memory of who arrived when.
#[must_use]
pub fn who_answers<'a>(present: &[&'a str], newcomer: &str) -> Option<&'a str> {
    present
        .iter()
        .filter(|identity| **identity != newcomer)
        .min()
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(points: Vec<f64>) -> Stroke {
        Stroke {
            points,
            color: "#1b1f27".to_string(),
            width: 2.0,
        }
    }

    #[test]
    fn a_mark_needs_at_least_two_points() {
        assert!(stroke(vec![0.1, 0.1, 0.2, 0.2]).is_drawable());
        // 点が1つでは線にならない。
        assert!(!stroke(vec![0.1, 0.1]).is_drawable());
        assert!(!stroke(vec![]).is_drawable());
        // 対にならない座標は崩れた入力。
        assert!(!stroke(vec![0.1, 0.1, 0.2]).is_drawable());
    }

    #[test]
    fn drawing_accumulates_and_clearing_empties() {
        let mut board = Board::default();
        board.apply(Message::Draw {
            stroke: stroke(vec![0.0, 0.0, 1.0, 1.0]),
        });
        board.apply(Message::Draw {
            stroke: stroke(vec![0.0, 1.0, 1.0, 0.0]),
        });
        assert_eq!(board.strokes.len(), 2);
        board.apply(Message::Clear);
        assert!(board.strokes.is_empty());
    }

    #[test]
    fn a_broken_mark_is_dropped_rather_than_drawn() {
        let mut board = Board::default();
        board.apply(Message::Draw {
            stroke: stroke(vec![0.1, 0.1, 0.2]),
        });
        assert!(board.strokes.is_empty());
    }

    #[test]
    fn opening_and_closing_are_shared() {
        let mut board = Board::default();
        assert!(!board.open);
        board.apply(Message::Open);
        assert!(board.open);
        board.apply(Message::Close);
        assert!(!board.open);
    }

    #[test]
    fn catching_up_replaces_rather_than_adds() {
        let mut board = Board::default();
        board.apply(Message::Draw {
            stroke: stroke(vec![0.5, 0.5, 0.6, 0.6]),
        });
        board.apply(Message::Sync {
            open: true,
            strokes: vec![stroke(vec![0.0, 0.0, 0.1, 0.1])],
        });
        // 自分が持っていた分は捨てる。遅れて入った側の「今まで」は当てにならない。
        assert_eq!(board.strokes.len(), 1);
        assert!(board.open);
    }

    #[test]
    fn a_sync_carrying_rubbish_does_not_poison_the_board() {
        let mut board = Board::default();
        board.apply(Message::Sync {
            open: true,
            strokes: vec![stroke(vec![0.1]), stroke(vec![0.0, 0.0, 1.0, 1.0])],
        });
        assert_eq!(board.strokes.len(), 1);
    }

    #[test]
    fn the_board_stops_growing_forever() {
        let mut board = Board::default();
        for _ in 0..(STROKE_LIMIT + 10) {
            board.apply(Message::Draw {
                stroke: stroke(vec![0.0, 0.0, 1.0, 1.0]),
            });
        }
        assert_eq!(board.strokes.len(), STROKE_LIMIT);
    }

    #[test]
    fn exactly_one_person_answers_a_newcomer() {
        let present = ["USER-C", "USER-A", "USER-B", "USER-NEW"];
        // 全員が同じ規則で同じ答えを出すので、返事は1つで足りる。
        assert_eq!(who_answers(&present, "USER-NEW"), Some("USER-A"));
    }

    #[test]
    fn a_newcomer_never_answers_itself() {
        assert_eq!(who_answers(&["USER-NEW"], "USER-NEW"), None);
        // 先に居た人が1人だけなら、その人が答える。
        assert_eq!(
            who_answers(&["USER-Z", "USER-NEW"], "USER-NEW"),
            Some("USER-Z")
        );
    }

    #[test]
    fn a_message_survives_the_round_trip() {
        for message in [
            Message::Open,
            Message::Close,
            Message::Clear,
            Message::Hello,
            Message::Draw {
                stroke: stroke(vec![0.0, 0.0, 1.0, 1.0]),
            },
            Message::Sync {
                open: true,
                strokes: vec![stroke(vec![0.2, 0.2, 0.3, 0.3])],
            },
        ] {
            assert_eq!(Message::read(&message.write()), Some(message));
        }
    }

    #[test]
    fn something_unreadable_is_ignored_rather_than_breaking_the_room() {
        // データチャネルは共有物。知らない形が流れてきても止まらないこと。
        for payload in ["", "{}", "not json", r#"{"kind":"未知の種類"}"#] {
            assert_eq!(Message::read(payload), None);
        }
    }
}

// --- 画面 ------------------------------------------------------------------

use leptos::prelude::*;

/// The drawing surface (C-10-12).
///
/// The marks are kept as fractions of the surface, so the same board looks
/// right in windows of different sizes. Redrawing happens whenever the board
/// changes rather than incrementally: a board of at most [`STROKE_LIMIT`]
/// marks is cheap to draw, and incremental drawing would need the canvas and
/// the list to stay in step, which is the same trap as keeping a diff.
#[component]
pub fn Whiteboard(board: RwSignal<Board>, on_draw: Callback<Stroke>) -> impl IntoView {
    let drawing = RwSignal::new(Vec::<f64>::new());

    // 板が変わるたびに描き直す。
    Effect::new(move |_| {
        let current = board.get();
        repaint(&current, &drawing.get_untracked());
    });

    view! {
        <div class="whiteboard">
            <canvas
                id="whiteboard-surface"
                class="whiteboard-surface"
                on:pointerdown=move |event: leptos::ev::PointerEvent| {
                    drawing.set(Vec::new());
                    add_point(drawing, &event);
                }
                on:pointermove=move |event: leptos::ev::PointerEvent| {
                    // 押している間だけ。押さずに動かしても線は引かない。
                    if drawing.with_untracked(Vec::is_empty) {
                        return;
                    }
                    add_point(drawing, &event);
                    let live = drawing.get_untracked();
                    board.with_untracked(|current| repaint(current, &live));
                }
                on:pointerup=move |_| {
                    let points = drawing.get_untracked();
                    drawing.set(Vec::new());
                    let stroke = Stroke { points, color: INK.to_string(), width: 2.0 };
                    if stroke.is_drawable() {
                        board.update(|current| current.strokes.push(stroke.clone()));
                        on_draw.run(stroke);
                    }
                }
                on:pointerleave=move |_| drawing.set(Vec::new())
            ></canvas>
        </div>
    }
}

/// The colour of a mark. One colour for now; the spec asks for no choice.
const INK: &str = "#1b1f27";

#[cfg(feature = "hydrate")]
fn add_point(drawing: RwSignal<Vec<f64>>, event: &leptos::ev::PointerEvent) {
    use leptos::wasm_bindgen::JsCast as _;

    let Some(canvas) = event
        .target()
        .and_then(|target| target.dyn_into::<leptos::web_sys::HtmlCanvasElement>().ok())
    else {
        return;
    };
    let box_ = canvas.get_bounding_client_rect();
    if box_.width() <= 0.0 || box_.height() <= 0.0 {
        return;
    }
    // 画面の大きさで割って持つ。相手の窓が違っても同じ位置に出る。
    let x = (f64::from(event.client_x()) - box_.left()) / box_.width();
    let y = (f64::from(event.client_y()) - box_.top()) / box_.height();
    drawing.update(|points| {
        points.push(x.clamp(0.0, 1.0));
        points.push(y.clamp(0.0, 1.0));
    });
}

#[cfg(not(feature = "hydrate"))]
fn add_point(_drawing: RwSignal<Vec<f64>>, _event: &leptos::ev::PointerEvent) {}

/// Draw the whole board, plus the mark being made right now.
#[cfg(feature = "hydrate")]
fn repaint(board: &Board, live: &[f64]) {
    use leptos::wasm_bindgen::JsCast as _;

    let Some(canvas) = leptos::web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id("whiteboard-surface"))
        .and_then(|element| {
            element
                .dyn_into::<leptos::web_sys::HtmlCanvasElement>()
                .ok()
        })
    else {
        return;
    };
    // 表示の大きさと描画の大きさを合わせる。ずれると線がぼける。
    let width = canvas.client_width().max(1);
    let height = canvas.client_height().max(1);
    if canvas.width() != width as u32 {
        canvas.set_width(width as u32);
    }
    if canvas.height() != height as u32 {
        canvas.set_height(height as u32);
    }

    let Some(pen) = canvas.get_context("2d").ok().flatten().and_then(|context| {
        context
            .dyn_into::<leptos::web_sys::CanvasRenderingContext2d>()
            .ok()
    }) else {
        return;
    };
    pen.clear_rect(0.0, 0.0, f64::from(width), f64::from(height));
    pen.set_line_cap("round");
    pen.set_line_join("round");

    for stroke in &board.strokes {
        trace(&pen, stroke, f64::from(width), f64::from(height));
    }
    if live.len() >= 4 {
        trace(
            &pen,
            &Stroke {
                points: live.to_vec(),
                color: INK.to_string(),
                width: 2.0,
            },
            f64::from(width),
            f64::from(height),
        );
    }
}

#[cfg(not(feature = "hydrate"))]
fn repaint(_board: &Board, _live: &[f64]) {}

#[cfg(feature = "hydrate")]
fn trace(
    pen: &leptos::web_sys::CanvasRenderingContext2d,
    stroke: &Stroke,
    width: f64,
    height: f64,
) {
    if !stroke.is_drawable() {
        return;
    }
    pen.set_stroke_style_str(&stroke.color);
    pen.set_line_width(stroke.width);
    pen.begin_path();
    pen.move_to(stroke.points[0] * width, stroke.points[1] * height);
    for pair in stroke.points[2..].chunks_exact(2) {
        pen.line_to(pair[0] * width, pair[1] * height);
    }
    pen.stroke();
}
