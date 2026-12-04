use eframe::egui::{CursorIcon, Pos2, Rect, Vec2, pos2, vec2};

const MINIMUM_SIDE_FRACTION: f32 = 0.1;
const MATCHING_RATIO_TOLERANCE: f32 = 0.01;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AspectRatio {
    Square,
    Standard,
    Widescreen,
    Free,
}

impl AspectRatio {
    pub const ALL: [Self; 4] = [Self::Square, Self::Standard, Self::Widescreen, Self::Free];

    pub fn label(self) -> &'static str {
        match self {
            Self::Square => "1:1",
            Self::Standard => "4:3",
            Self::Widescreen => "16:9",
            Self::Free => "None",
        }
    }

    pub fn ratio(self) -> Option<f32> {
        match self {
            Self::Square => Some(1.0),
            Self::Standard => Some(4.0 / 3.0),
            Self::Widescreen => Some(16.0 / 9.0),
            Self::Free => None,
        }
    }

    pub fn matching(crop: Rect) -> Self {
        Self::ALL
            .into_iter()
            .find(|aspect| {
                aspect.ratio().is_some_and(|ratio| {
                    (crop.aspect_ratio() / ratio - 1.0).abs() <= MATCHING_RATIO_TOLERANCE
                })
            })
            .unwrap_or(Self::Free)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropHandle {
    Move,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl CropHandle {
    fn moves_left(self) -> bool {
        matches!(self, Self::Left | Self::TopLeft | Self::BottomLeft)
    }

    fn moves_right(self) -> bool {
        matches!(self, Self::Right | Self::TopRight | Self::BottomRight)
    }

    fn moves_top(self) -> bool {
        matches!(self, Self::Top | Self::TopLeft | Self::TopRight)
    }

    fn moves_bottom(self) -> bool {
        matches!(self, Self::Bottom | Self::BottomLeft | Self::BottomRight)
    }

    pub fn cursor(self, dragging: bool) -> CursorIcon {
        match self {
            Self::Move if dragging => CursorIcon::Grabbing,
            Self::Move => CursorIcon::Grab,
            Self::Left | Self::Right => CursorIcon::ResizeHorizontal,
            Self::Top | Self::Bottom => CursorIcon::ResizeVertical,
            Self::TopLeft | Self::BottomRight => CursorIcon::ResizeNwSe,
            Self::TopRight | Self::BottomLeft => CursorIcon::ResizeNeSw,
        }
    }
}

pub fn full(width: u32, height: u32) -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(width as f32, height as f32))
}

pub fn center_square(width: u32, height: u32) -> Rect {
    let side = width.min(height);
    let left = (width - side) / 2;
    let top = (height - side) / 2;
    Rect::from_min_max(
        pos2(left as f32, top as f32),
        pos2((left + side) as f32, (top + side) as f32),
    )
}

pub fn initial(width: u32, height: u32, square: bool) -> Rect {
    if square {
        center_square(width, height)
    } else {
        full(width, height)
    }
}

pub fn fitted(crop: Rect, width: u32, height: u32) -> Rect {
    let bounds = full(width, height);
    let inside = crop.intersect(bounds);
    if inside.width() >= 1.0 && inside.height() >= 1.0 {
        inside
    } else {
        bounds
    }
}

pub fn pixel_bounds(crop: Rect, width: u32, height: u32) -> (u32, u32, u32, u32) {
    let crop = fitted(crop, width, height);
    let left = (crop.min.x.round() as u32).min(width.saturating_sub(1));
    let top = (crop.min.y.round() as u32).min(height.saturating_sub(1));
    let right = (crop.max.x.round() as u32).clamp(left + 1, width.max(left + 1));
    let bottom = (crop.max.y.round() as u32).clamp(top + 1, height.max(top + 1));
    (left, top, right - left, bottom - top)
}

pub fn uv(crop: Rect, width: u32, height: u32) -> Rect {
    let crop = fitted(crop, width, height);
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    Rect::from_min_max(
        pos2(crop.min.x / width, crop.min.y / height),
        pos2(crop.max.x / width, crop.max.y / height),
    )
}

pub fn minimum_side(width: u32, height: u32) -> f32 {
    (width.min(height) as f32 * MINIMUM_SIDE_FRACTION).max(1.0)
}

pub fn dragged(start: Rect, handle: CropHandle, delta: Vec2, width: u32, height: u32) -> Rect {
    let bounds = full(width, height);
    let start = fitted(start, width, height);
    if handle == CropHandle::Move {
        let horizontal = delta.x.max(-start.min.x).min(bounds.max.x - start.max.x);
        let vertical = delta.y.max(-start.min.y).min(bounds.max.y - start.max.y);
        return start.translate(vec2(horizontal, vertical));
    }
    let minimum = minimum_side(width, height);
    let minimum_width = minimum.min(bounds.width());
    let minimum_height = minimum.min(bounds.height());
    let mut crop = start;
    if handle.moves_left() {
        crop.min.x = (start.min.x + delta.x)
            .min(start.max.x - minimum_width)
            .max(0.0);
    }
    if handle.moves_right() {
        crop.max.x = (start.max.x + delta.x)
            .max(start.min.x + minimum_width)
            .min(bounds.max.x);
    }
    if handle.moves_top() {
        crop.min.y = (start.min.y + delta.y)
            .min(start.max.y - minimum_height)
            .max(0.0);
    }
    if handle.moves_bottom() {
        crop.max.y = (start.max.y + delta.y)
            .max(start.min.y + minimum_height)
            .min(bounds.max.y);
    }
    crop
}

fn largest_size(ratio: f32, available: Vec2) -> Vec2 {
    if available.x / available.y >= ratio {
        vec2(available.y * ratio, available.y)
    } else {
        vec2(available.x, available.x / ratio)
    }
}

fn minimum_size(ratio: f32, width: u32, height: u32) -> Vec2 {
    let side = minimum_side(width, height);
    let size = if ratio >= 1.0 {
        vec2(side * ratio, side)
    } else {
        vec2(side, side / ratio)
    };
    let largest = largest_size(ratio, full(width, height).size());
    vec2(size.x.min(largest.x), size.y.min(largest.y))
}

fn kept_inside(crop: Rect, bounds: Rect) -> Rect {
    let horizontal = (bounds.min.x - crop.min.x).max(0.0) + (bounds.max.x - crop.max.x).min(0.0);
    let vertical = (bounds.min.y - crop.min.y).max(0.0) + (bounds.max.y - crop.max.y).min(0.0);
    crop.translate(vec2(horizontal, vertical))
}

pub fn largest_centered(ratio: f32, width: u32, height: u32) -> Rect {
    let bounds = full(width, height);
    Rect::from_center_size(bounds.center(), largest_size(ratio, bounds.size()))
}

pub fn with_aspect(crop: Rect, ratio: f32, width: u32, height: u32) -> Rect {
    let bounds = full(width, height);
    let crop = fitted(crop, width, height);
    let area = crop.width() * crop.height();
    let largest = largest_size(ratio, bounds.size());
    let minimum = minimum_size(ratio, width, height);
    let preferred_width = (area * ratio).sqrt().clamp(minimum.x, largest.x);
    let size = vec2(preferred_width, preferred_width / ratio);
    kept_inside(Rect::from_center_size(crop.center(), size), bounds)
}

pub fn dragged_with_aspect(
    start: Rect,
    handle: CropHandle,
    delta: Vec2,
    ratio: f32,
    width: u32,
    height: u32,
) -> Rect {
    if handle == CropHandle::Move {
        return dragged(start, handle, delta, width, height);
    }
    let bounds = full(width, height);
    let start = fitted(start, width, height);
    let minimum = minimum_size(ratio, width, height);
    let horizontal = handle.moves_left() || handle.moves_right();
    let vertical = handle.moves_top() || handle.moves_bottom();
    let anchor_x = if handle.moves_left() {
        start.max.x
    } else {
        start.min.x
    };
    let anchor_y = if handle.moves_top() {
        start.max.y
    } else {
        start.min.y
    };
    let available_width = if !horizontal {
        bounds.width()
    } else if handle.moves_left() {
        anchor_x
    } else {
        bounds.max.x - anchor_x
    };
    let available_height = if !vertical {
        bounds.height()
    } else if handle.moves_top() {
        anchor_y
    } else {
        bounds.max.y - anchor_y
    };
    let horizontal_delta = if handle.moves_left() {
        -delta.x
    } else {
        delta.x
    };
    let vertical_delta = if handle.moves_top() {
        -delta.y
    } else {
        delta.y
    };
    let proposed_width = start.width() + horizontal_delta;
    let proposed_height = start.height() + vertical_delta;
    let wanted_width = match (horizontal, vertical) {
        (true, true) => proposed_width.max(proposed_height * ratio),
        (true, false) => proposed_width,
        _ => proposed_height * ratio,
    };
    let maximum_width = available_width.min(available_height * ratio);
    let new_width = wanted_width.clamp(minimum.x.min(maximum_width), maximum_width);
    let new_size = vec2(new_width, new_width / ratio);
    let left = if !horizontal {
        start.center().x - new_size.x / 2.0
    } else if handle.moves_left() {
        anchor_x - new_size.x
    } else {
        anchor_x
    };
    let top = if !vertical {
        start.center().y - new_size.y / 2.0
    } else if handle.moves_top() {
        anchor_y - new_size.y
    } else {
        anchor_y
    };
    kept_inside(Rect::from_min_size(pos2(left, top), new_size), bounds)
}

pub fn handle_at(crop_on_screen: Rect, pointer: Pos2, grab_distance: f32) -> Option<CropHandle> {
    if !crop_on_screen.expand(grab_distance).contains(pointer) {
        return None;
    }
    let inner_horizontal = grab_distance.min(crop_on_screen.width() / 4.0);
    let inner_vertical = grab_distance.min(crop_on_screen.height() / 4.0);
    let left = pointer.x <= crop_on_screen.min.x + inner_horizontal;
    let right = pointer.x >= crop_on_screen.max.x - inner_horizontal;
    let top = pointer.y <= crop_on_screen.min.y + inner_vertical;
    let bottom = pointer.y >= crop_on_screen.max.y - inner_vertical;
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => CropHandle::TopLeft,
        (_, true, true, _) => CropHandle::TopRight,
        (true, _, _, true) => CropHandle::BottomLeft,
        (_, true, _, true) => CropHandle::BottomRight,
        (true, _, _, _) => CropHandle::Left,
        (_, true, _, _) => CropHandle::Right,
        (_, _, true, _) => CropHandle::Top,
        (_, _, _, true) => CropHandle::Bottom,
        _ => CropHandle::Move,
    })
}
