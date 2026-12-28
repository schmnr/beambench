//! Convert PDF stroke patterns to separate, open centerlines before clipping.

use super::*;
use std::rc::Rc;

#[derive(Clone)]
pub(in crate::import_pdf) struct Dash {
    lengths: Rc<[f64]>,
    first: usize,
    remaining: f64,
}

impl Dash {
    pub(in crate::import_pdf) fn parse(
        doc: &Document,
        operands: &[Object],
    ) -> Result<Option<Self>, String> {
        let invalid = "Invalid PDF line dash pattern";
        let [array, phase] = operands else {
            return Err(invalid.into());
        };
        let number = |object: &Object| {
            let (_, value) = doc.dereference(object).map_err(|_| invalid)?;
            let n = f64::from(value.as_float().map_err(|_| invalid)?);
            if !(0.0..=10_000_000.0).contains(&n) {
                return Err(invalid);
            }
            Ok(n)
        };
        let mut offset = number(phase)?;
        let array = doc
            .dereference(array)
            .and_then(|(_, a)| a.as_array())
            .map_err(|_| invalid)?;
        if array.is_empty() {
            return Ok(None);
        }
        if array.len() > 256 {
            return Err("PDF dash pattern length limit exceeded".into());
        }
        let mut lengths = array.iter().map(number).collect::<Result<Vec<_>, _>>()?;
        // An odd array alternates starting with ink and starting with a gap.
        if lengths.len() % 2 == 1 {
            lengths.extend_from_within(..);
        }
        let period = lengths.iter().sum::<f64>();
        if period == 0. {
            return Err(invalid.into());
        }
        if lengths.iter().skip(1).step_by(2).all(|v| *v == 0.) {
            return Ok(None);
        }
        offset %= period;
        // Accumulate in the same order as the period. Subtracting many
        // short lengths from a much larger phase can lose them to rounding.
        let mut end = 0.;
        for (first, &len) in lengths.iter().enumerate() {
            end += len;
            if offset < end {
                let remaining = end - offset;
                return Ok(Some(Self {
                    lengths: lengths.into(),
                    first,
                    remaining,
                }));
            }
            offset -= len;
        }
        Err(invalid.into())
    }

    pub(super) fn stroke(
        &self,
        path: &VecPath,
        ctm: Transform2D,
        budget: &mut Budget,
    ) -> Result<VecPath, String> {
        // A zero-length dash can be a round dot. A laser centerline cannot
        // represent it without inventing a dwell or dropping the mark.
        if self.lengths.iter().step_by(2).any(|&n| n == 0.) {
            return Err(
                "PDF dotted strokes need to be converted to outlines before importing.".into(),
            );
        }
        let inverse = ctm
            .inverse()
            .ok_or("Cannot measure a PDF dash under a singular transform")?;
        let mut strokes = Vec::new();
        for line in lines(path, budget)? {
            let (mut index, mut left) = (self.first, self.remaining);
            let mut run = Vec::new();
            for pair in line.0.windows(2) {
                let [a, b] = [pair[0], pair[1]];
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                // Measure in the user space at paint time. Keep output points
                // in page space even for rotation, shear and unequal scaling.
                let length =
                    (inverse.a * dx + inverse.c * dy).hypot(inverse.b * dx + inverse.d * dy);
                if !length.is_finite() {
                    return Err("Invalid PDF dash length".into());
                }
                let point = |distance: f64| {
                    if distance == length {
                        b
                    } else {
                        let t = distance / length;
                        Coord {
                            x: a.x + dx * t,
                            y: a.y + dy * t,
                        }
                    }
                };
                let mut start = 0.;
                while start < length {
                    charge(&mut budget.points, 1, "dash expansion")?;
                    let step = left.min(length - start);
                    let end = if step == length - start {
                        length
                    } else {
                        start + step
                    };
                    if step > 0. && end <= start {
                        return Err("PDF dash precision limit exceeded".into());
                    }
                    if step > 0. && index % 2 == 0 {
                        if run.is_empty() {
                            charge(&mut budget.points, 1, "dash expansion")?;
                            run.push(point(start));
                        }
                        run.push(point(end));
                    } else if step > 0. && !run.is_empty() {
                        strokes.push(LineString(std::mem::take(&mut run)));
                    }
                    start = end;
                    left -= step;
                    if left == 0. {
                        index = (index + 1) % self.lengths.len();
                        left = self.lengths[index];
                    }
                }
            }
            if !run.is_empty() {
                strokes.push(LineString(run))
            }
        }
        Ok(line_path(strokes, false))
    }
}
