use super::*;

pub(super) type Position = (f64, f64);

pub(super) fn angle(stop: &ThemeStop) -> f64 {
    (stop.y - 0.5).atan2(stop.x - 0.5)
}

fn spread(look: &ThemeLook) -> f64 {
    look.stops.get(1).map_or(40_f64.to_radians(), |second| {
        let delta = angle(second) - angle(&look.stops[0]);
        delta.sin().atan2(delta.cos()).abs()
    })
}

fn fan(mut look: ThemeLook, spread: f64) -> ThemeLook {
    let first = &look.stops[0];
    let hue = angle(first);
    let radius = (first.x - 0.5).hypot(first.y - 0.5).clamp(0.25, 0.5);
    let spread = spread.clamp(8_f64.to_radians(), 150_f64.to_radians());
    for (index, stop) in look.stops.iter_mut().enumerate().skip(1) {
        let (sin, cos) = (hue + if index == 1 { spread } else { -spread }).sin_cos();
        let lightness = stop_lightness(stop);
        stop.x = 0.5 + cos * radius;
        stop.y = 0.5 + sin * radius;
        stop.color = ThemeColor {
            a: stop.color.a,
            ..pad_color(stop.x, stop.y, lightness)
        };
    }
    look
}

fn add_color(look: &ThemeLook, independent: bool) -> ThemeLook {
    let next = look.with_added_stop();
    if independent || look.stops.is_empty() || next.stops.len() == look.stops.len() {
        return next;
    }
    fan(next, spread(look))
}

pub(super) fn added(look: &ThemeLook, independent: bool) -> Option<(ThemeLook, usize)> {
    let index = look.stops.len();
    (index < MAX_THEME_STOPS).then(|| (add_color(look, independent), index))
}

pub(super) fn removed(
    look: &ThemeLook,
    independent: bool,
    selected: usize,
) -> Option<(ThemeLook, usize)> {
    let last = look.stops.len().checked_sub(1).filter(|&last| last > 0)?;
    let index = if independent {
        selected.min(last)
    } else {
        last
    };
    Some((look.without_stop(index), index.saturating_sub(1)))
}

pub(super) fn linked(
    look: &ThemeLook,
    index: usize,
    target: Position,
    independent: bool,
) -> ThemeLook {
    if independent || look.stops.len() <= 1 {
        return look.with_stop_at(index, target.0, target.1);
    }
    if index == 0 {
        return fan(look.with_stop_at(0, target.0, target.1), spread(look));
    }
    let delta = (target.1 - 0.5).atan2(target.0 - 0.5) - angle(&look.stops[0]);
    let turn = delta.sin().atan2(delta.cos());
    fan(look.clone(), if index == 1 { turn } else { -turn })
}

pub(super) fn stepped(
    before: &ProfileTheme,
    part: Part,
    key: &str,
    fine: bool,
    independent: bool,
) -> Option<ProfileTheme> {
    let value = part.value(&before.look);
    let degrees = matches!(part, Part::Color(_) | Part::Direction);
    let amount = if fine { 0.25 } else { 1. };
    let sign = if matches!(key, "left" | "down") {
        -1.
    } else {
        1.
    };
    let v = match key {
        "home" => 0.,
        "end" if degrees => 359.,
        "end" => 1.,
        _ if degrees => (value + sign * 5. * amount).rem_euclid(360.),
        _ => (value + sign * 0.05 * amount).clamp(0., 1.),
    };
    let mut next = before.clone();
    match part {
        Part::Color(i) => {
            let s = before.look.stops.get(i)?;
            next.look = if matches!(key, "up" | "down") {
                before.look.with_stop_lightness(
                    i,
                    (stop_lightness(s) + sign * 0.04 * amount).clamp(0., 1.),
                )
            } else {
                let r = (s.x - 0.5).hypot(s.y - 0.5).clamp(0.02, 0.5);
                let (sin, cos) = v.to_radians().sin_cos();
                linked(&before.look, i, (0.5 + cos * r, 0.5 + sin * r), independent)
            };
        }
        Part::Lightness(i) if i >= before.look.stops.len() => return None,
        _ => part.set(&mut next.look, v),
    }
    Some(next)
}

#[cfg(test)]
#[path = "palette_tests.rs"]
mod tests;
