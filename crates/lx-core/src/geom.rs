//! Integer geometry in physical pixels. Screen capture is pixel-exact work, so the
//! core never uses floats or logical (scaled) units.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// A half-open rectangle: it covers `x..x+w` and `y..y+h`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// Builds the rectangle spanned by two corner points, in any order.
    /// Both corners are inclusive pixel positions, so a click without a drag is 1x1.
    pub fn from_corners(a: Point, b: Point) -> Self {
        let x0 = a.x.min(b.x);
        let y0 = a.y.min(b.y);
        let x1 = a.x.max(b.x);
        let y1 = a.y.max(b.y);
        Self { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1 }
    }

    pub fn from_ltrb(l: i32, t: i32, r: i32, b: i32) -> Self {
        Self { x: l, y: t, w: r - l, h: b - t }
    }

    pub const fn right(&self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub const fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub const fn area(&self) -> i64 {
        if self.is_empty() {
            0
        } else {
            self.w as i64 * self.h as i64
        }
    }

    pub const fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.right() && p.y < self.bottom()
    }

    pub fn contains_rect(&self, o: &Rect) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }

    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let l = self.x.max(o.x);
        let t = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        if r > l && b > t {
            Some(Rect::from_ltrb(l, t, r, b))
        } else {
            None
        }
    }

    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Rect::from_ltrb(
            self.x.min(o.x),
            self.y.min(o.y),
            self.right().max(o.right()),
            self.bottom().max(o.bottom()),
        )
    }

    pub fn translate(&self, dx: i32, dy: i32) -> Rect {
        Rect { x: self.x + dx, y: self.y + dy, ..*self }
    }

    pub fn inflate(&self, d: i32) -> Rect {
        Rect { x: self.x - d, y: self.y - d, w: self.w + 2 * d, h: self.h + 2 * d }
    }

    /// Moves the rectangle the minimum distance needed to sit inside `bounds`.
    /// If it is larger than `bounds` it is aligned to the top-left corner.
    #[cfg(test)]
    pub fn clamp_inside(&self, bounds: &Rect) -> Rect {
        let mut r = *self;
        if r.right() > bounds.right() {
            r.x = bounds.right() - r.w;
        }
        if r.bottom() > bounds.bottom() {
            r.y = bounds.bottom() - r.h;
        }
        r.x = r.x.max(bounds.x);
        r.y = r.y.max(bounds.y);
        r
    }

    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2, self.y + self.h / 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_inclusive() {
        let r = Rect::from_corners(Point::new(10, 10), Point::new(10, 10));
        assert_eq!(r, Rect::new(10, 10, 1, 1));
        let r = Rect::from_corners(Point::new(20, 5), Point::new(10, 15));
        assert_eq!(r, Rect::new(10, 5, 11, 11));
    }

    #[test]
    fn intersect_and_union() {
        let a = Rect::new(0, 0, 100, 100);
        let b = Rect::new(50, 50, 100, 100);
        assert_eq!(a.intersect(&b), Some(Rect::new(50, 50, 50, 50)));
        assert_eq!(a.union(&b), Rect::new(0, 0, 150, 150));
        assert_eq!(a.intersect(&Rect::new(100, 0, 10, 10)), None);
    }

    #[test]
    fn negative_coordinates_work() {
        // A monitor to the left of the primary has negative x.
        let m = Rect::new(-2560, 0, 2560, 1440);
        assert!(m.contains(Point::new(-1, 0)));
        assert!(!m.contains(Point::new(0, 0)));
        assert_eq!(m.right(), 0);
    }

    #[test]
    fn clamp_inside_moves_minimally() {
        let b = Rect::new(0, 0, 100, 100);
        assert_eq!(Rect::new(90, 90, 20, 20).clamp_inside(&b), Rect::new(80, 80, 20, 20));
        assert_eq!(Rect::new(-5, 10, 20, 20).clamp_inside(&b), Rect::new(0, 10, 20, 20));
    }
}
