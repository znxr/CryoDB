use ratatui::{
    Frame,
    layout::{Alignment, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

const ART: &str = include_str!("../../../../assets/ascii/cryo.txt");

type Art = Vec<Vec<char>>;

fn full() -> Art {
    let rows: Art = ART.lines().map(|line| line.chars().collect()).collect();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    rows.into_iter()
        .map(|mut row| {
            row.resize(width, ' ');
            row
        })
        .collect()
}

pub(crate) fn art_for(width: u16, height: u16) -> Option<Art> {
    let art = full();
    let fits = art.first().map_or(0, Vec::len) <= usize::from(width)
        && art.len() + 2 <= usize::from(height);
    fits.then_some(art)
}

fn paint(ch: char) -> Color {
    match ch {
        '*' | '+' => Color::Rgb(139, 92, 246),
        '=' => Color::Rgb(167, 139, 250),
        '#' | '%' => Color::Rgb(118, 110, 140),
        _ => Color::Rgb(226, 222, 236),
    }
}

fn line(row: &[char]) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut color = None;
    for &ch in row {
        let next = paint(ch);
        if color != Some(next) && !run.is_empty() {
            spans.push(Span::styled(
                std::mem::take(&mut run),
                Style::default().fg(color.unwrap_or(next)),
            ));
        }
        color = Some(next);
        run.push(ch);
    }
    if let Some(color) = color {
        spans.push(Span::styled(run, Style::default().fg(color)));
    }
    Line::from(spans)
}

pub(crate) fn draw(frame: &mut Frame<'_>, art: &Art) {
    let area = frame.area();
    let mut lines: Vec<Line> = art.iter().map(|row| line(row)).collect();
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled(
            "Cryo",
            Style::default()
                .fg(Color::Rgb(244, 242, 250))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(" {}", env!("CARGO_PKG_VERSION")),
            Style::default().fg(Color::Rgb(150, 140, 190)),
        ),
    ]));
    let height = (lines.len() as u16).min(area.height);
    let rect = Rect {
        x: area.x,
        y: area.y + area.height.saturating_sub(height) / 2,
        width: area.width,
        height,
    };
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_shows_only_when_it_fits() {
        let art = art_for(200, 80).unwrap();
        assert_eq!(art.len(), ART.lines().count());
        assert!(art.iter().all(|row| row.len() == art[0].len()));
        let width = art[0].len() as u16;
        let height = art.len() as u16 + 2;
        assert!(art_for(width, height).is_some());
        assert!(art_for(width - 1, height).is_none());
        assert!(art_for(width, height - 1).is_none());
        assert!(art_for(120, 40).is_none());
    }
}
