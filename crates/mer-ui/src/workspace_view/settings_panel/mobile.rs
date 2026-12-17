//! Settings > Mobile: secret-free LAN QR pairing for `mer-mobile` (Android).

use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use mer_bridge_proto::PairingPayload;
use qrcodegen::{QrCode, QrCodeEcc};

use super::{Ui, WorkspaceView, pill, read_only, setting_row};

/// Cached LAN pairing snapshot computed when opening Settings > Mobile.
#[derive(Debug, Clone)]
pub(super) struct MobilePairingState {
    pub payload: Result<PairingPayload, String>,
}

impl MobilePairingState {
    pub(super) fn refresh() -> Self {
        let payload = mer_agents::build_local_pairing(22, 600).map_err(|err| err.to_string());
        Self { payload }
    }
}

fn render_qr_matrix(ui: Ui, uri: &str) -> AnyElement {
    let Ok(qr) = QrCode::encode_text(uri, QrCodeEcc::Medium) else {
        return read_only(ui, "QR generation failed");
    };
    let size = qr.size();
    let cell = ui.px(4.0);
    let rows = (0..size).map(|y| {
        let cols = (0..size).map(|x| {
            let dark = qr.get_module(x, y);
            div().size(cell).bg(if dark { gpui::rgb(0x0011_111b) } else { gpui::rgb(0x00ff_ffff) })
        });
        div().flex().flex_row().children(cols)
    });
    div()
        .p(ui.px(10.0))
        .rounded_lg()
        .bg(gpui::rgb(0x00ff_ffff))
        .border_1()
        .border_color(ui.hairline)
        .flex()
        .flex_col()
        .children(rows)
        .into_any_element()
}

impl WorkspaceView {
    pub(super) fn render_mobile(&self, ui: Ui, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let state = self.settings.mobile.as_ref();
        let refresh_btn = pill(ui, ("mobile-refresh", 0), "Refresh".to_owned(), false).on_click(
            cx.listener(|this, _: &ClickEvent, _window, cx| {
                this.settings.mobile = Some(MobilePairingState::refresh());
                cx.notify();
            }),
        );

        let Some(state) = state else {
            return vec![setting_row(
                ui,
                "Pair Android (LAN Only)",
                "Generates a secret-free QR with your LAN IP and SSH host key fingerprint",
                refresh_btn.into_any_element(),
            )];
        };

        match &state.payload {
            Ok(payload) => {
                let uri = payload.to_uri();
                let copy_uri = uri.clone();
                let copy_btn = pill(ui, ("mobile-copy-uri", 0), "Copy URI".to_owned(), true)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_uri.clone()));
                        this.settings.message = Some("Pairing URI copied to clipboard".to_owned());
                        cx.notify();
                    }));
                vec![
                    setting_row(
                        ui,
                        "Pair Android (LAN Only)",
                        "Scan with mer-mobile → Hosts → Pair. Contains zero secrets or private keys.",
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap_2()
                            .child(render_qr_matrix(ui, &uri))
                            .child(
                                div().flex().flex_row().gap_2().child(refresh_btn).child(copy_btn),
                            )
                            .into_any_element(),
                    ),
                    setting_row(
                        ui,
                        "LAN endpoint",
                        "Strict RFC1918 local network address over standard SSH",
                        read_only(
                            ui,
                            &format!("{}@{}:{}", payload.user, payload.host, payload.port),
                        ),
                    ),
                    setting_row(
                        ui,
                        "SSH Host Fingerprint (Ed25519)",
                        "Pinned by mer-mobile to prevent LAN MITM",
                        div()
                            .text_xs()
                            .text_color(ui.dim)
                            .max_w(px(340.0))
                            .child(SharedString::from(payload.host_fp.clone()))
                            .into_any_element(),
                    ),
                    setting_row(
                        ui,
                        "Bridge command",
                        "Executed over SSH without opening any extra port",
                        read_only(ui, &payload.bridge_cmd),
                    ),
                ]
            }
            Err(error) => vec![setting_row(
                ui,
                "Pair Android (LAN Only)",
                error,
                refresh_btn.into_any_element(),
            )],
        }
    }
}
