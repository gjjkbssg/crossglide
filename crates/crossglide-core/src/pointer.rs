use crate::frame::Screen;

const EDGE_MARGIN: f64 = 1.0;
const RETURN_INSET: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    fn is_horizontal(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn right(&self) -> f64 {
        self.x + self.w
    }

    fn bottom(&self) -> f64 {
        self.y + self.h
    }

    fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    fn distance_sq(&self, p: Point) -> f64 {
        let dx = (self.x - p.x).max(0.0).max(p.x - self.right());
        let dy = (self.y - p.y).max(0.0).max(p.y - self.bottom());
        dx * dx + dy * dy
    }
}

#[derive(Debug, Clone, Copy)]
struct Remote {
    x: f64,
    y: f64,
    origin: Rect,
    screen: Screen,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RemoteMove {
    Moved,
    Leave { warp_to: Point },
}

#[derive(Debug)]
pub struct PointerModel {
    side: Side,
    speed: f64,
    displays: Vec<Rect>,
    remote: Option<Remote>,
}

fn span(screen: &Screen) -> (f64, f64) {
    (
        f64::from(screen.w.saturating_sub(1)),
        f64::from(screen.h.saturating_sub(1)),
    )
}

fn fraction(value: f64, start: f64, length: f64) -> f64 {
    if length > 0.0 {
        ((value - start) / length).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl PointerModel {
    pub fn new(side: Side, speed: f64) -> Self {
        Self {
            side,
            speed,
            displays: Vec::new(),
            remote: None,
        }
    }

    pub fn set_displays(&mut self, displays: Vec<Rect>) {
        self.displays = displays;
    }

    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    pub fn position(&self) -> Option<(i32, i32)> {
        self.remote.map(|r| (r.x.round() as i32, r.y.round() as i32))
    }

    fn display_at(&self, p: Point) -> Option<Rect> {
        self.displays
            .iter()
            .copied()
            .min_by(|a, b| a.distance_sq(p).total_cmp(&b.distance_sq(p)))
            .filter(|d| d.w > 0.0 && d.h > 0.0)
    }

    pub fn try_enter(&mut self, pos: Point, dx: f64, dy: f64, screen: Screen) -> Option<Point> {
        if self.remote.is_some() || screen.w == 0 || screen.h == 0 {
            return None;
        }
        let d = self.display_at(pos)?;
        let (pushing, beyond) = match self.side {
            Side::Right => (
                dx > 0.0 && pos.x >= d.right() - EDGE_MARGIN,
                Point {
                    x: d.right() + 1.0,
                    y: pos.y,
                },
            ),
            Side::Left => (dx < 0.0 && pos.x < d.x + EDGE_MARGIN, Point { x: d.x - 1.0, y: pos.y }),
            Side::Bottom => (
                dy > 0.0 && pos.y >= d.bottom() - EDGE_MARGIN,
                Point {
                    x: pos.x,
                    y: d.bottom() + 1.0,
                },
            ),
            Side::Top => (dy < 0.0 && pos.y < d.y + EDGE_MARGIN, Point { x: pos.x, y: d.y - 1.0 }),
        };
        if !pushing || self.displays.iter().any(|other| other.contains(beyond)) {
            return None;
        }
        let (sw, sh) = span(&screen);
        let (sx, sy) = (f64::from(screen.x), f64::from(screen.y));
        let (x, y) = match self.side {
            Side::Right => (sx, sy + fraction(pos.y, d.y, d.h) * sh),
            Side::Left => (sx + sw, sy + fraction(pos.y, d.y, d.h) * sh),
            Side::Bottom => (sx + fraction(pos.x, d.x, d.w) * sw, sy),
            Side::Top => (sx + fraction(pos.x, d.x, d.w) * sw, sy + sh),
        };
        self.remote = Some(Remote {
            x,
            y,
            origin: d,
            screen,
        });
        Some(Point {
            x: pos.x.clamp(d.x, (d.right() - 1.0).max(d.x)),
            y: pos.y.clamp(d.y, (d.bottom() - 1.0).max(d.y)),
        })
    }

    pub fn move_remote(&mut self, dx: f64, dy: f64, allow_leave: bool) -> RemoteMove {
        let Some(mut r) = self.remote else {
            return RemoteMove::Moved;
        };
        let scale = self.speed
            * if r.screen.scale_permille == 0 {
                1.0
            } else {
                f64::from(r.screen.scale_permille) / 1000.0
            };
        let (sw, sh) = span(&r.screen);
        let (sx, sy) = (f64::from(r.screen.x), f64::from(r.screen.y));
        r.x += dx * scale;
        r.y += dy * scale;
        let crossed_back = match self.side {
            Side::Right => r.x < sx,
            Side::Left => r.x > sx + sw,
            Side::Bottom => r.y < sy,
            Side::Top => r.y > sy + sh,
        };
        r.x = r.x.clamp(sx, sx + sw);
        r.y = r.y.clamp(sy, sy + sh);
        self.remote = Some(r);
        if crossed_back && allow_leave {
            return RemoteMove::Leave {
                warp_to: self.leave().unwrap_or(Point { x: 0.0, y: 0.0 }),
            };
        }
        RemoteMove::Moved
    }

    pub fn leave(&mut self) -> Option<Point> {
        let r = self.remote.take()?;
        let d = self.displays.iter().copied().find(|d| *d == r.origin).or_else(|| {
            self.display_at(Point {
                x: r.origin.x + r.origin.w / 2.0,
                y: r.origin.y + r.origin.h / 2.0,
            })
        })?;
        let (sw, sh) = span(&r.screen);
        let along = if self.side.is_horizontal() {
            fraction(r.y, f64::from(r.screen.y), sh)
        } else {
            fraction(r.x, f64::from(r.screen.x), sw)
        };
        let inset = RETURN_INSET.min(d.w / 2.0).min(d.h / 2.0);
        Some(match self.side {
            Side::Right => Point {
                x: d.right() - inset,
                y: d.y + along * (d.h - 1.0).max(0.0),
            },
            Side::Left => Point {
                x: d.x + inset,
                y: d.y + along * (d.h - 1.0).max(0.0),
            },
            Side::Bottom => Point {
                x: d.x + along * (d.w - 1.0).max(0.0),
                y: d.bottom() - inset,
            },
            Side::Top => Point {
                x: d.x + along * (d.w - 1.0).max(0.0),
                y: d.y + inset,
            },
        })
    }

    pub fn update_screen(&mut self, screen: Screen) {
        if let Some(r) = self.remote.as_mut() {
            r.screen = screen;
            let (sw, sh) = span(&screen);
            r.x = r.x.clamp(f64::from(screen.x), f64::from(screen.x) + sw);
            r.y = r.y.clamp(f64::from(screen.y), f64::from(screen.y) + sh);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1440.0,
        h: 900.0,
    };
    const WINDOWS: Screen = Screen {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
        scale_permille: 1000,
    };

    fn model(side: Side) -> PointerModel {
        let mut m = PointerModel::new(side, 1.0);
        m.set_displays(vec![MAC]);
        m
    }

    #[test]
    fn pushing_through_the_configured_edge_enters_at_the_proportional_position() {
        let mut m = model(Side::Right);
        let pin = m.try_enter(Point { x: 1439.0, y: 450.0 }, 3.0, 0.0, WINDOWS).unwrap();
        assert_eq!(pin, Point { x: 1439.0, y: 450.0 });
        assert_eq!(m.position(), Some((0, 540)));
    }

    #[test]
    fn nothing_happens_away_from_the_edge_or_when_moving_inward() {
        let mut m = model(Side::Right);
        assert_eq!(m.try_enter(Point { x: 700.0, y: 450.0 }, 5.0, 0.0, WINDOWS), None);
        assert_eq!(m.try_enter(Point { x: 1439.0, y: 450.0 }, -5.0, 0.0, WINDOWS), None);
        assert_eq!(m.try_enter(Point { x: 1439.0, y: 450.0 }, 0.0, 5.0, WINDOWS), None);
        assert_eq!(m.try_enter(Point { x: 0.0, y: 450.0 }, -5.0, 0.0, WINDOWS), None);
        assert!(!m.is_remote());
    }

    #[test]
    fn a_fast_approach_does_not_cross_before_the_cursor_reaches_the_edge() {
        let mut m = model(Side::Right);
        assert_eq!(m.try_enter(Point { x: 1400.0, y: 450.0 }, 60.0, 0.0, WINDOWS), None);
        assert_eq!(m.try_enter(Point { x: 1438.0, y: 450.0 }, 60.0, 0.0, WINDOWS), None);
        assert!(m.try_enter(Point { x: 1439.5, y: 450.0 }, 60.0, 0.0, WINDOWS).is_some());
        let mut m = model(Side::Left);
        assert_eq!(m.try_enter(Point { x: 1.0, y: 450.0 }, -60.0, 0.0, WINDOWS), None);
        assert!(m.try_enter(Point { x: 0.5, y: 450.0 }, -60.0, 0.0, WINDOWS).is_some());
    }

    #[test]
    fn an_unknown_screen_size_cannot_be_entered() {
        let mut m = model(Side::Right);
        assert_eq!(
            m.try_enter(Point { x: 1439.0, y: 450.0 }, 3.0, 0.0, Screen::default()),
            None
        );
    }

    #[test]
    fn an_adjacent_mac_display_takes_precedence_over_the_remote_screen() {
        let mut m = model(Side::Right);
        m.set_displays(vec![
            MAC,
            Rect {
                x: 1440.0,
                y: 0.0,
                w: 1920.0,
                h: 1080.0,
            },
        ]);
        assert_eq!(m.try_enter(Point { x: 1439.0, y: 450.0 }, 3.0, 0.0, WINDOWS), None);
        let pin = m.try_enter(Point { x: 3359.0, y: 540.0 }, 3.0, 0.0, WINDOWS);
        assert_eq!(pin, Some(Point { x: 3359.0, y: 540.0 }));
    }

    #[test]
    fn remote_motion_is_scaled_by_dpi_and_speed_and_clamped_to_the_screen() {
        let mut m = PointerModel::new(Side::Right, 2.0);
        m.set_displays(vec![MAC]);
        let hidpi = Screen {
            scale_permille: 1500,
            ..WINDOWS
        };
        m.try_enter(Point { x: 1439.0, y: 0.0 }, 1.0, 0.0, hidpi).unwrap();
        assert_eq!(m.move_remote(10.0, 20.0, true), RemoteMove::Moved);
        assert_eq!(m.position(), Some((30, 60)));
        m.move_remote(1e6, 1e6, true);
        assert_eq!(m.position(), Some((1919, 1079)));
        m.move_remote(0.0, -1e6, true);
        assert_eq!(m.position(), Some((1919, 0)));
    }

    #[test]
    fn sub_pixel_motion_accumulates_instead_of_being_dropped() {
        let mut m = model(Side::Right);
        m.try_enter(Point { x: 1439.0, y: 0.0 }, 1.0, 0.0, WINDOWS).unwrap();
        for _ in 0..10 {
            m.move_remote(0.25, 0.0, true);
        }
        assert_eq!(m.position(), Some((3, 0)));
    }

    #[test]
    fn crossing_back_returns_to_the_mac_at_the_proportional_position() {
        let mut m = model(Side::Right);
        m.try_enter(Point { x: 1439.0, y: 0.0 }, 1.0, 0.0, WINDOWS).unwrap();
        m.move_remote(500.0, 1079.0, true);
        match m.move_remote(-501.0, 0.0, true) {
            RemoteMove::Leave { warp_to } => assert_eq!(warp_to, Point { x: 1438.0, y: 899.0 }),
            RemoteMove::Moved => panic!("expected to leave"),
        }
        assert!(!m.is_remote());
    }

    #[test]
    fn a_held_button_keeps_the_cursor_on_the_remote_screen() {
        let mut m = model(Side::Right);
        m.try_enter(Point { x: 1439.0, y: 0.0 }, 1.0, 0.0, WINDOWS).unwrap();
        assert_eq!(m.move_remote(-50.0, 0.0, false), RemoteMove::Moved);
        assert_eq!(m.position(), Some((0, 0)));
        assert!(m.is_remote());
    }

    #[test]
    fn every_side_enters_and_returns_through_its_own_edge() {
        let cases = [
            (Side::Right, Point { x: 1439.0, y: 300.0 }, (5.0, 0.0), (-10.0, 0.0)),
            (Side::Left, Point { x: 0.0, y: 300.0 }, (-5.0, 0.0), (10.0, 0.0)),
            (Side::Bottom, Point { x: 480.0, y: 899.0 }, (0.0, 5.0), (0.0, -10.0)),
            (Side::Top, Point { x: 480.0, y: 0.0 }, (0.0, -5.0), (0.0, 10.0)),
        ];
        for (side, at, push, pull) in cases {
            let mut m = model(side);
            assert!(
                m.try_enter(at, push.0, push.1, WINDOWS).is_some(),
                "{side:?} did not enter"
            );
            match m.move_remote(pull.0, pull.1, true) {
                RemoteMove::Leave { warp_to } => {
                    assert!(
                        MAC.contains(warp_to),
                        "{side:?} returned outside the display: {warp_to:?}"
                    );
                    assert!(
                        (warp_to.x - at.x).abs() <= 2.0 && (warp_to.y - at.y).abs() <= 2.0,
                        "{side:?}: {warp_to:?}"
                    );
                    assert_eq!(
                        m.try_enter(warp_to, pull.0, pull.1, WINDOWS),
                        None,
                        "{side:?} re-entered immediately"
                    );
                }
                RemoteMove::Moved => panic!("{side:?} did not leave"),
            }
        }
    }

    #[test]
    fn a_shrinking_remote_screen_pulls_the_cursor_back_inside() {
        let mut m = model(Side::Right);
        m.try_enter(Point { x: 1439.0, y: 899.0 }, 1.0, 0.0, WINDOWS).unwrap();
        m.move_remote(1900.0, 0.0, true);
        m.update_screen(Screen {
            w: 1280,
            h: 720,
            ..WINDOWS
        });
        assert_eq!(m.position(), Some((1279, 719)));
    }
}
