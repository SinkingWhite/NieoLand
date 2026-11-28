use egui::{pos2, vec2, Color32, Mesh, Pos2, Rect, Vec2};
use lyon_tessellation::{
    geometry_builder::BuffersBuilder, math::point, path::Path, FillOptions, FillTessellator,
    FillVertex, VertexBuffers,
};
use serde::{Deserialize, Serialize};

pub const FILLET: f32 = 13.0;
pub const BREAK: f32 = 64.0;
pub const JOIN: f32 = 30.0;
const K: f32 = 0.5523;

pub fn expansion_progress(size: Vec2, compact: Vec2, expanded: Vec2) -> f32 {
    let delta = expanded - compact;
    let span = delta.length_sq();
    if span < 1.0 {
        return 0.0;
    }
    ((size - compact).dot(delta) / span).clamp(0.0, 1.0)
}

#[cfg(test)]
mod expansion_tests {
    use super::*;

    #[test]
    fn same_width_subtitle_morph_uses_height_in_both_directions() {
        let compact = vec2(640.0, 60.0);
        let expanded = vec2(640.0, 466.0);
        for t in [0.0, 0.1, 0.5, 0.9, 1.0] {
            let size = compact + (expanded - compact) * t;
            assert!((expansion_progress(size, compact, expanded) - t).abs() < 0.001);
        }
        let wider_compact = vec2(700.0, 36.0);
        assert_eq!(expansion_progress(expanded, wider_compact, expanded), 1.0);
        assert_eq!(
            expansion_progress(wider_compact, wider_compact, expanded),
            0.0
        );
    }
}

pub fn navigation_span(body: Rect, widths: &[f32]) -> (f32, f32) {
    let sum = widths.iter().sum::<f32>();
    match widths {
        [first, middle @ .., last] => {
            let start = body.left() + 112.0 - first / 2.0;
            let end = (body.right() - 112.0 + last / 2.0).min(body.right() - 50.0);
            (
                start,
                ((end - start - sum) / (middle.len() + 1) as f32).max(8.0),
            )
        }
        _ => (body.center().x - sum / 2.0, 16.0),
    }
}

pub fn approaches(target: Rect, previous: Pos2, point: Pos2, dt: f32, scale: f32) -> bool {
    if dt <= 0.0 || dt > 0.08 || target.contains(point) {
        return false;
    }
    let delta = point - previous;
    let velocity = delta / dt;
    let speed_squared = velocity.length_sq();
    if speed_squared < (80.0 * scale).powi(2) {
        return false;
    }
    let offset = target.center() - point;
    let arrival = offset.dot(velocity) / speed_squared;
    offset.length_sq() <= (360.0 * scale).powi(2)
        && (0.12..=0.39).contains(&arrival)
        && target.contains(point + velocity * arrival)
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub fn horizontal(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    pub fn snap(area: Rect, body: Rect) -> (Self, f32) {
        let edge = [
            (Self::Top, Self::Top.depth(area, body)),
            (Self::Bottom, Self::Bottom.depth(area, body)),
            (Self::Left, Self::Left.depth(area, body) * 1.35),
            (Self::Right, Self::Right.depth(area, body) * 1.35),
        ]
        .into_iter()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(Self::Top, |choice| choice.0);
        let start = edge.along(area.min);
        let end = edge.along(area.max);
        let fraction = if end > start {
            ((edge.along(body.center()) - start) / (end - start)).clamp(0.0, 1.0)
        } else {
            0.5
        };
        (edge, fraction)
    }

    pub fn along(self, point: Pos2) -> f32 {
        if self.horizontal() {
            point.x
        } else {
            point.y
        }
    }

    pub fn depth(self, area: Rect, body: Rect) -> f32 {
        match self {
            Self::Top => body.top() - area.top(),
            Self::Bottom => area.bottom() - body.bottom(),
            Self::Left => body.left() - area.left(),
            Self::Right => area.right() - body.right(),
        }
    }

    fn line(self, area: Rect) -> f32 {
        match self {
            Self::Top => area.top(),
            Self::Bottom => area.bottom(),
            Self::Left => area.left(),
            Self::Right => area.right(),
        }
    }

    pub fn body(self, area: Rect, size: Vec2, fraction: f32) -> Rect {
        let start = self.along(area.min);
        let end = self.along(area.max);
        let length = if self.horizontal() { size.x } else { size.y };
        let margin = (length / 2.0 + FILLET + 6.0).min((end - start) / 2.0);
        let along = (start + (end - start) * fraction).clamp(start + margin, end - margin);
        let min = match self {
            Self::Top => pos2(along - size.x / 2.0, area.top()),
            Self::Bottom => pos2(along - size.x / 2.0, area.bottom() - size.y),
            Self::Left => pos2(area.left(), along - size.y / 2.0),
            Self::Right => pos2(area.right() - size.x, along - size.y / 2.0),
        };
        Rect::from_min_size(min, size)
    }

    fn map(self, line: f32, u: f32, v: f32) -> Pos2 {
        match self {
            Self::Top => pos2(u, line + v),
            Self::Bottom => pos2(u, line - v),
            Self::Left => pos2(line + v, u),
            Self::Right => pos2(line - v, u),
        }
    }
}

/// Even-odd point-in-polygon for the drawn capsule outline, in the same
/// logical coordinates. Used for hover detection now that the window no longer
/// carries an integer region.
pub fn contains(outline: &[Pos2], point: Pos2) -> bool {
    if outline.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut previous = outline.len() - 1;
    for index in 0..outline.len() {
        let (xi, yi) = (outline[index].x, outline[index].y);
        let (xj, yj) = (outline[previous].x, outline[previous].y);
        if (yi > point.y) != (yj > point.y) && point.x < (xj - xi) * (point.y - yi) / (yj - yi) + xi
        {
            inside = !inside;
        }
        previous = index;
    }
    inside
}

#[derive(Clone, Copy)]
pub struct Spring {
    pub x: f32,
    pub target: f32,
    velocity: f32,
}

impl Spring {
    pub fn new(value: f32) -> Self {
        Self {
            x: value,
            target: value,
            velocity: 0.0,
        }
    }

    pub fn step(&mut self, dt: f32, stiffness: f32, ratio: f32) -> bool {
        // Snap inside one pixel / 24 px per second: both are invisible at 165 Hz,
        // and the old 0.05 px / 0.4 px-per-second tail kept the renderer repainting
        // long after the capsule had visually landed (the "slow tail" users read as
        // dropped frames).
        if (self.x - self.target).abs() <= 1.0 && self.velocity.abs() <= 24.0 {
            self.x = self.target;
            self.velocity = 0.0;
            return false;
        }
        let count = (dt * 240.0).ceil().max(1.0) as usize;
        let h = dt / count as f32;
        let damping = 2.0 * ratio * stiffness.sqrt();
        for _ in 0..count {
            self.velocity += (-stiffness * (self.x - self.target) - damping * self.velocity) * h;
            self.x += self.velocity * h;
        }
        true
    }
}

fn cubic(points: &mut Vec<Pos2>, start: Pos2, a: Pos2, b: Pos2, end: Pos2) {
    for i in 1..10 {
        let t = i as f32 / 10.0;
        let q = 1.0 - t;
        let offset = (a - start) * (3.0 * q * q * t)
            + (b - start) * (3.0 * q * t * t)
            + (end - start) * t.powi(3);
        points.push(start + offset);
    }
    points.push(end);
}

pub fn attached(body: Rect, edge: Edge, radius: f32, strip: bool) -> Vec<Pos2> {
    let (a, b, line, depth) = match edge {
        Edge::Top => (body.left(), body.right(), body.top(), body.height()),
        Edge::Bottom => (body.left(), body.right(), body.bottom(), body.height()),
        Edge::Left => (body.top(), body.bottom(), body.left(), body.width()),
        Edge::Right => (body.top(), body.bottom(), body.right(), body.width()),
    };
    let m = |u, v| edge.map(line, u, v);
    let fillet = if strip { 0.0 } else { FILLET.min(depth / 2.0) };
    let r = radius.min(depth / 2.0).min((b - a) / 2.0);
    let mut p = vec![m(a - fillet, 0.0), m(b + fillet, 0.0)];
    cubic(
        &mut p,
        m(b + fillet, 0.0),
        m(b + fillet * (1.0 - K), 0.0),
        m(b, fillet * (1.0 - K)),
        m(b, fillet),
    );
    p.push(m(b, depth - r));
    cubic(
        &mut p,
        m(b, depth - r),
        m(b, depth - r * (1.0 - K)),
        m(b - r * (1.0 - K), depth),
        m(b - r, depth),
    );
    p.push(m(a + r, depth));
    cubic(
        &mut p,
        m(a + r, depth),
        m(a + r * (1.0 - K), depth),
        m(a, depth - r * (1.0 - K)),
        m(a, depth - r),
    );
    p.push(m(a, fillet));
    cubic(
        &mut p,
        m(a, fillet),
        m(a, fillet * (1.0 - K)),
        m(a - fillet * (1.0 - K), 0.0),
        m(a - fillet, 0.0),
    );
    p
}

pub fn detached(body: Rect, r: f32, velocity: Vec2) -> Vec<Pos2> {
    let [x, y, right, bottom] = [body.left(), body.top(), body.right(), body.bottom()];
    let r = r.min(body.width() / 2.0).min(body.height() / 2.0);
    let mut p = vec![pos2(x + r, y), pos2(right - r, y)];
    cubic(
        &mut p,
        pos2(right - r, y),
        pos2(right - r + r * K, y),
        pos2(right, y + r - r * K),
        pos2(right, y + r),
    );
    p.push(pos2(right, bottom - r));
    cubic(
        &mut p,
        pos2(right, bottom - r),
        pos2(right, bottom - r + r * K),
        pos2(right - r + r * K, bottom),
        pos2(right - r, bottom),
    );
    p.push(pos2(x + r, bottom));
    cubic(
        &mut p,
        pos2(x + r, bottom),
        pos2(x + r - r * K, bottom),
        pos2(x, bottom - r + r * K),
        pos2(x, bottom - r),
    );
    p.push(pos2(x, y + r));
    cubic(
        &mut p,
        pos2(x, y + r),
        pos2(x, y + r - r * K),
        pos2(x + r - r * K, y),
        pos2(x + r, y),
    );
    let amount = (velocity.length() / 2600.0).min(1.0);
    if amount >= 0.004 {
        let direction = velocity.normalized();
        let lag = body.width().max(body.height()) * 0.3 * amount;
        for vertex in &mut p {
            let radial = *vertex - body.center();
            let tail = (1.0 - radial.normalized().dot(direction)) * 0.5;
            let along = direction * radial.dot(direction);
            let squeeze = 1.0 - 0.38 * amount * tail.powf(1.2);
            let push = -lag * tail.powf(1.6) + lag * 0.12 * (1.0 - tail).powi(2);
            *vertex = body.center() + along + (radial - along) * squeeze + direction * push;
        }
    }
    p
}

pub fn drag_outline(body: Rect, edge: Edge, area: Rect, velocity: Vec2) -> Vec<Pos2> {
    let gap = edge.depth(area, body);
    if !(0.0..BREAK).contains(&gap) {
        return detached(body, 17.0, velocity);
    }
    let (line, length, depth) = match edge {
        Edge::Top => (area.top(), body.width(), body.height()),
        Edge::Bottom => (area.bottom(), body.width(), body.height()),
        Edge::Left => (area.left(), body.height(), body.width()),
        Edge::Right => (area.right(), body.height(), body.width()),
    };
    let center = edge.along(body.center());
    let half = length / 2.0;
    let stretch = gap / BREAK;
    let waist = half + ((length * 0.035).clamp(2.5, 7.0) - half) * stretch.sqrt();
    let fillet = FILLET * (1.0 - stretch * 0.25);
    let blend = (stretch * 3.0).min(1.0);
    let flare = (waist + FILLET * blend * blend * (3.0 - 2.0 * blend)).min(half);
    let middle = (gap * 0.5).max(fillet).min(gap);
    let lip = (17.0 * stretch).min(depth / 2.0).min(half - flare);
    let rim = 17.0_f32.min(depth / 2.0).min(half);
    let m = |x, y| edge.map(line, center + x, y);
    let mut points = vec![m(-waist - fillet, 0.0), m(waist + fillet, 0.0)];
    cubic(
        &mut points,
        m(waist + fillet, 0.0),
        m(waist + fillet * (1.0 - K), 0.0),
        m(waist, middle * (1.0 - K)),
        m(waist, middle),
    );
    cubic(
        &mut points,
        m(waist, middle),
        m(waist, middle + (gap - middle) * K),
        m(flare - (flare - waist) * K, gap),
        m(flare, gap),
    );
    points.push(m(half - lip, gap));
    cubic(
        &mut points,
        m(half - lip, gap),
        m(half - lip * (1.0 - K), gap),
        m(half, gap + lip * (1.0 - K)),
        m(half, gap + lip),
    );
    points.push(m(half, gap + depth - rim));
    cubic(
        &mut points,
        m(half, gap + depth - rim),
        m(half, gap + depth - rim * (1.0 - K)),
        m(half - rim * (1.0 - K), gap + depth),
        m(half - rim, gap + depth),
    );
    points.push(m(-half + rim, gap + depth));
    cubic(
        &mut points,
        m(-half + rim, gap + depth),
        m(-half + rim * (1.0 - K), gap + depth),
        m(-half, gap + depth - rim * (1.0 - K)),
        m(-half, gap + depth - rim),
    );
    points.push(m(-half, gap + lip));
    cubic(
        &mut points,
        m(-half, gap + lip),
        m(-half, gap + lip * (1.0 - K)),
        m(-half + lip * (1.0 - K), gap),
        m(-half + lip, gap),
    );
    points.push(m(-flare, gap));
    cubic(
        &mut points,
        m(-flare, gap),
        m(-flare + (flare - waist) * K, gap),
        m(-waist, middle + (gap - middle) * K),
        m(-waist, middle),
    );
    cubic(
        &mut points,
        m(-waist, middle),
        m(-waist, middle * (1.0 - K)),
        m(-waist - fillet * (1.0 - K), 0.0),
        m(-waist - fillet, 0.0),
    );
    points
}

pub fn mesh(outline: &[Pos2], color: impl Fn(Pos2) -> Color32) -> Mesh {
    let mut builder = Path::builder();
    builder.begin(point(outline[0].x, outline[0].y));
    for p in &outline[1..] {
        builder.line_to(point(p.x, p.y));
    }
    builder.end(true);
    let mut buffers: VertexBuffers<Pos2, u32> = VertexBuffers::new();
    let _ = FillTessellator::new().tessellate_path(
        &builder.build(),
        &FillOptions::default(),
        &mut BuffersBuilder::new(&mut buffers, |v: FillVertex<'_>| {
            pos2(v.position().x, v.position().y)
        }),
    );
    let mut mesh = Mesh::default();
    for p in buffers.vertices {
        mesh.colored_vertex(p, color(p));
    }
    mesh.indices = buffers.indices;
    mesh
}

pub fn feathered_mesh(outline: &[Pos2], scale: f32) -> Mesh {
    let mut points = outline.to_vec();
    points.dedup_by(|a, b| a.distance_sq(*b) < 0.0001);
    if points.len() > 2 && points[0].distance_sq(*points.last().unwrap()) < 0.0001 {
        points.pop();
    }
    if points.len() < 3 {
        return Mesh::default();
    }
    let mut mesh = mesh(&points, |_| Color32::WHITE);
    let count = points.len();
    let area: f32 = (0..count)
        .map(|i| {
            let a = points[i];
            let b = points[(i + 1) % count];
            a.x * b.y - b.x * a.y
        })
        .sum();
    let outward = |edge: Vec2| vec2(edge.y, -edge.x).normalized() * area.signum();
    let start = mesh.vertices.len() as u32;
    for i in 0..count {
        let previous = outward(points[i] - points[(i + count - 1) % count]);
        let next = outward(points[(i + 1) % count] - points[i]);
        let normal = (previous + next).normalized();
        let distance = 1.0 / (scale.max(0.5) * normal.dot(next).max(0.5));
        mesh.colored_vertex(points[i], Color32::WHITE);
        mesh.colored_vertex(points[i] + normal * distance, Color32::TRANSPARENT);
    }
    for i in 0..count as u32 {
        let a = start + i * 2;
        let b = start + ((i + 1) % count as u32) * 2;
        mesh.indices
            .extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
    }
    mesh
}

pub fn drip(edge: Edge, area: Rect, center: f32, radius: f32) -> Vec<Pos2> {
    if radius <= 0.4 {
        return Vec::new();
    }
    let r = radius;
    let f = 0.8 * r;
    let line = edge.line(area);
    let m = |u, v| edge.map(line, center + u, v);
    let mut path = vec![m(-r - f, 0.0), m(r + f, 0.0)];
    cubic(
        &mut path,
        m(r + f, 0.0),
        m(r + f * (1.0 - K), 0.0),
        m(r, f * (1.0 - K)),
        m(r, f * 0.9),
    );
    cubic(
        &mut path,
        m(r, f * 0.9),
        m(r, f + r * 0.9),
        m(-r, f + r * 0.9),
        m(-r, f * 0.9),
    );
    cubic(
        &mut path,
        m(-r, f * 0.9),
        m(-r, f * (1.0 - K)),
        m(-r - f * (1.0 - K), 0.0),
        m(-r - f, 0.0),
    );
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    #[test]
    fn approach_requires_a_nearby_forward_intersection() {
        let capsule = Rect::from_min_size(pos2(500.0, 0.0), vec2(150.0, 34.0));
        let at = pos2(575.0, 180.0);
        assert!(approaches(capsule, at + vec2(0.0, 16.0), at, 0.027, 1.0));
        assert!(!approaches(capsule, at - vec2(0.0, 16.0), at, 0.027, 1.0));
        assert!(!approaches(capsule, at + vec2(16.0, 0.0), at, 0.027, 1.0));
        assert!(!approaches(capsule, at, at, 0.027, 1.0));
    }

    #[test]
    fn strip_depth_is_four_logical_pixels_on_each_edge() {
        let area = Rect::from_min_max(pos2(-1280.0, 80.0), pos2(0.0, 1040.0));
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            let size = if edge.horizontal() {
                vec2(96.0, 4.0)
            } else {
                vec2(4.0, 96.0)
            };
            let body = edge.body(area, size, 0.7);
            let outline = Rect::from_points(&attached(body, edge, 1.0, true));
            assert_eq!(edge.depth(area, outline), 0.0);
            assert_eq!(outline.size(), size);
        }
    }

    #[test]
    fn drag_breaks_at_sixty_four_logical_pixels() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0));
        let original = Edge::Top.body(area, vec2(150.0, 34.0), 0.5);
        for (distance, remains_attached) in
            [(30.0, true), (63.0, true), (64.0, false), (100.0, false)]
        {
            let shifted = original.translate(vec2(0.0, distance));
            let outline = Rect::from_points(&drag_outline(shifted, Edge::Top, area, Vec2::ZERO));
            assert_eq!(outline.top() <= 0.0, remains_attached);
        }
    }

    #[test]
    fn snap_preserves_destination_position_with_negative_origin_and_scaled_display() {
        let work = Rect::from_min_max(pos2(-1920.0, -200.0), pos2(0.0, 840.0));
        let dragged = Rect::from_center_size(pos2(-1911.0, 580.0), vec2(51.0, 225.0));
        let (edge, fraction) = Edge::snap(work, dragged);
        assert_eq!((edge, fraction), (Edge::Left, 0.75));

        let scale = 1.5;
        let logical = Rect::from_min_max(work.min / scale, work.max / scale);
        let body = edge.body(logical, vec2(34.0, 150.0), fraction);
        assert!((body.left() * scale - work.left()).abs() < 0.5);
        assert!((body.center().y * scale - 580.0).abs() < 0.5);
    }

    #[test]
    fn snap_uses_the_drawn_capsule_and_prefers_top_on_similar_gaps() {
        let work = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let size = vec2(150.0, 34.0);
        let near_left = Rect::from_center_size(pos2(85.0, 45.0), size);
        assert_eq!(Edge::snap(work, near_left), (Edge::Left, 0.075));
        let similar_gaps = near_left.translate(vec2(12.0, 0.0));
        assert_eq!(Edge::snap(work, similar_gaps).0, Edge::Top);
    }

    #[test]
    fn expansion_spring_overshoots_then_settles() {
        let mut width = Spring::new(150.0);
        width.target = 640.0;
        let mut overshot = false;
        for _ in 0..240 {
            width.step(1.0 / 120.0, 300.0, 0.62);
            overshot |= width.x > width.target;
        }
        assert!(overshot);
        assert_eq!(width.x, width.target);
    }

    #[test]
    fn contains_follows_the_drawn_outline_not_its_bounding_box() {
        let square = vec![
            pos2(0.0, 0.0),
            pos2(10.0, 0.0),
            pos2(10.0, 10.0),
            pos2(0.0, 10.0),
        ];
        assert!(contains(&square, pos2(5.0, 5.0)));
        assert!(!contains(&square, pos2(-1.0, 5.0)));
        assert!(!contains(&square, pos2(11.0, 5.0)));
        assert!(!contains(&square, pos2(5.0, 11.0)));
        assert!(!contains(&[], pos2(0.0, 0.0)));
    }

    #[test]
    fn contains_rejects_the_round_corner_of_a_capsule() {
        let body = Rect::from_min_size(pos2(0.0, 0.0), vec2(180.0, 36.0));
        let outline = attached(body, Edge::Bottom, 17.0, false);
        assert!(contains(&outline, body.center()));
        // A capsule corner is outside the radius, but inside the bounding box.
        assert!(!contains(&outline, pos2(1.0, 1.0)));
    }
}
