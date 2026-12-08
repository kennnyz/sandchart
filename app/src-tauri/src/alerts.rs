//! Alert events to the UI (`alert-fired`, `alerts-changed`) and fired alerts to the OS as
//! notifications. Nothing leaves the machine.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sandchart_core::alert::{Alert, AlertKind, Direction, Watch};
use sandchart_core::format_scaled;
use sandchart_engine::{AlertEvent, Engine};
use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::broadcast;

use crate::dto::AlertDto;

/// Forwards alert events until the engine goes away.
pub async fn forward(
    mut events: broadcast::Receiver<AlertEvent>,
    engine: Arc<Engine>,
    app: AppHandle,
    russian: Arc<AtomicBool>,
) {
    loop {
        let event = match events.recv().await {
            Ok(e) => e,
            // Missed events: the UI reloads the list, which has every state.
            Err(broadcast::error::RecvError::Lagged(_)) => AlertEvent::Changed,
            Err(broadcast::error::RecvError::Closed) => return,
        };
        let sent = match event {
            AlertEvent::Changed => app.emit("alerts-changed", ()),
            AlertEvent::Fired(a) => {
                let edge = channel_edge(&engine, &a).await;
                let (title, body) = notification_text(&a, edge, russian.load(Ordering::Acquire));
                if let Err(e) = app.notification().builder().title(title).body(body).show() {
                    eprintln!("cannot show the notification of alert {}: {e}", a.id);
                }
                app.emit("alert-fired", AlertDto::from(a))
            }
        };
        if let Err(e) = sent {
            eprintln!("cannot emit an alert event: {e}");
        }
    }
}

/// The edge of a channel a fired alert reached: the one it watches, or for `cross` the one
/// nearer the price it fired at. `None` for any other alert, or when the drawing is gone.
async fn channel_edge(engine: &Engine, a: &Alert) -> Option<Edge> {
    let AlertKind::Drawing { drawing_id } = &a.kind else {
        return None;
    };
    let d = engine
        .drawing(drawing_id)
        .await
        .ok()??
        .rescaled(a.price_scale)?;
    let Watch::Edges { lower, upper } = Watch::of_drawing(&d.body)? else {
        return None;
    };
    Some(match a.direction {
        Direction::Above => Edge::Upper,
        Direction::Below => Edge::Lower,
        Direction::Cross => {
            let (t, p) = (a.triggered_at?, a.triggered_price?);
            let far = |l: &sandchart_core::alert::Level| l.at(t).map(|v| v.abs_diff(p));
            match (far(&upper), far(&lower)) {
                (Some(u), Some(l)) if l < u => Edge::Lower,
                (None, Some(_)) => Edge::Lower,
                _ => Edge::Upper,
            }
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    Upper,
    Lower,
}

/// Title and body of the OS notification of a fired alert; `edge` names the edge of a
/// channel it reached.
fn notification_text(a: &Alert, edge: Option<Edge>, russian: bool) -> (String, String) {
    let price = |p: i64| format_scaled(p, a.price_scale);
    let verb = match (a.direction, russian) {
        (Direction::Above, false) => "Crossed above",
        (Direction::Below, false) => "Crossed below",
        (Direction::Cross, false) => "Crossed",
        (Direction::Above, true) => "Пересёк вверх",
        (Direction::Below, true) => "Пересёк вниз",
        (Direction::Cross, true) => "Пересёк",
    };
    let level = match (&a.kind, edge, russian) {
        (AlertKind::Price { price: p }, _, _) => price(*p),
        (AlertKind::Drawing { .. }, None, false) => "the line".to_owned(),
        (AlertKind::Drawing { .. }, None, true) => "линию".to_owned(),
        (AlertKind::Drawing { .. }, Some(Edge::Upper), false) => "the upper edge".to_owned(),
        (AlertKind::Drawing { .. }, Some(Edge::Lower), false) => "the lower edge".to_owned(),
        (AlertKind::Drawing { .. }, Some(Edge::Upper), true) => "верхнюю границу".to_owned(),
        (AlertKind::Drawing { .. }, Some(Edge::Lower), true) => "нижнюю границу".to_owned(),
    };
    let now = a.triggered_price.map(price).unwrap_or_default();
    let now = if russian {
        format!("сейчас {now}")
    } else {
        format!("now {now}")
    };
    (
        a.instrument.symbol.clone(),
        format!("{verb} {level} · {now}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use sandchart_core::InstrumentId;

    fn fired(kind: AlertKind, direction: Direction) -> Alert {
        Alert {
            id: "a".into(),
            instrument: InstrumentId {
                source: "binance".into(),
                symbol: "BTCUSDT".into(),
            },
            price_scale: 2,
            kind,
            direction,
            active: false,
            created_at: 0,
            triggered_at: Some(1),
            triggered_price: Some(6_400_210),
        }
    }

    #[test]
    fn notification_text_names_the_pair_the_level_and_the_price() {
        let a = fired(AlertKind::Price { price: 6_400_000 }, Direction::Above);
        assert_eq!(
            notification_text(&a, None, false),
            (
                "BTCUSDT".to_owned(),
                "Crossed above 64000.00 · now 64002.10".to_owned()
            )
        );
        let a = fired(
            AlertKind::Drawing {
                drawing_id: "d".into(),
            },
            Direction::Cross,
        );
        assert_eq!(
            notification_text(&a, None, true).1,
            "Пересёк линию · сейчас 64002.10"
        );
        assert_eq!(
            notification_text(&a, Some(Edge::Upper), false).1,
            "Crossed the upper edge · now 64002.10"
        );
        assert_eq!(
            notification_text(&a, Some(Edge::Lower), true).1,
            "Пересёк нижнюю границу · сейчас 64002.10"
        );
    }
}
