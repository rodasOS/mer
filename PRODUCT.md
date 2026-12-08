<!-- impeccable-native:product-schema 1 -->
<!-- Fuentes: AGENTS.md, README.md, docs/ y respuestas de Mario en la ronda de init del 2026-12-07.
     Lo marcado (inferido) sale del repositorio y no fue confirmado palabra por palabra. -->

## Platform

native-desktop

## Stack

- Toolkit: GPUI (Zed), Rust 1.96, edición 2024. Fijado a un commit concreto (`rev=4a4c8150f03e`) en `Cargo.toml`; no se actualiza sin pedirlo (ADR 0001). `unsafe` denegado.
- Motor de terminal: `alacritty_terminal` 0.26. Persistencia: SQLite. IPC: socket Unix.
- Render: GPUI sobre wgpu, Vulkan primero (ADR 0007). Display server de referencia: Wayland (KDE Plasma). X11 existe en los paquetes públicos pero sin uso real probado.
- Fuente de tema: `crates/mer-config/src/theme.rs` (temas y colores de la terminal) y `crates/mer-ui/src/theme.rs` (`Palette`, `Chrome`, `hover()`, `hairline()`, sombras). La interfaz escala con `appearance.ui_scale` (`ui_px`, `set_rem_size`); la terminal tiene su propio `font_size` y zoom.
- Compilar y abrir: `cargo run`. Calidad: `cargo xtask ci` (fmt, clippy pedantic `-D warnings`, test).
- Ejecución aislada (no tocar el estado del mantenedor): ver «Probar sin tocar el estado del mantenedor» en `AGENTS.md`. Cliente de prueba con `env -u MER_SOCKET -u MER_PANE_ID`.

## Users

Un único mantenedor que trabaja varias horas al día con varios proyectos y agentes de programación (Claude Code, Codex, Gemini CLI, opencode) en paralelo, en su propia máquina (Fedora, KDE Plasma sobre Wayland, GPU AMD). Cambia de espacio y de pestaña con frecuencia y necesita saber de un vistazo qué agente trabaja, cuál lo espera y cuál terminó. Existen paquetes `.rpm`/`.deb` públicos, pero la máquina del mantenedor es la referencia (inferido de `AGENTS.md`).

## Purpose

Un emulador de terminal 100 % Rust, rápido y ligero, con espacios que duermen y detección de agentes. Éxito: abre en unos 300 ms, 0 % de CPU en reposo, y la interfaz nunca estorba al trabajo en la terminal. Prioridades en orden: rapidez y ligereza, espacios que duermen, detección de agentes, interfaz simple, panel de ajustes, estructura mantenible.

## Density

Alta y sobria: la terminal es lo principal y el chrome (barra lateral, pestañas, chips de rama git y node) es un instrumento, no un adorno. Barra lateral ocultable por completo; una terminal suelta no tiene barra de pestañas.

## Windowing

Una ventana principal redimensionable; la barra lateral va a la derecha por defecto (configurable) y se arrastra o se oculta. Decoraciones del lado del servidor de KWin (inferido). La ventana debe seguir viva sin ventana si `spaces.keep_running_on_close` está activo (ADR 0005).

## Input & Shortcuts

Teclado primero: todos los atajos se pueden cambiar en `[keys]` y admiten varias teclas con `|` (ver `docs/atajos.md`). El mouse es secundario: clic derecho para menús, arrastrar para reordenar, rueda y `Ctrl`+rueda para zoom. No se pueden alterar los atajos existentes sin pedirlo.

## Accessibility

Compromiso confirmado (2026-12-07): navegación por teclado completa y foco visible en todo lo interactivo. Lector de pantalla (roles, etiquetas): fuera de alcance por ahora; queda como oportunidad abierta, no como compromiso. Contraste suficiente sobre los temas incluidos (a comprobar, no medido).

## Performance Budget

Referencia medida con PGO (`docs/performance.md`): primer frame ~312-344 ms, CPU en reposo 0 %, RSS ~146-158 MiB. Reglas del proyecto: nada de trabajo nuevo en el hilo de render, ni sondeos periódicos (se usan eventos), y las animaciones no pueden mantener la CPU o la GPU despiertas en reposo.

## Anti-references

- Terminales pesadas con muchas funciones (Warp) y multiplexores que añaden una capa más.
- Transparencia o blur: se intentó el 2026-12-03 y se revirtió. Si se retoma, solo afecta fondos (botones, pestañas y colores intactos), se compara con la maqueta antes de entregar y no se apilan alfas.
- No añadir compatibilidad con otras plataformas sin que se pida.

## Open decisions

- Rediseño amplio autorizado (2026-12-07) para una prueba en rama `design/impeccable-native-trial`; la dirección visual concreta aún no está decidida y se decidirá en `critique` y `craft`.
- Compromiso de lector de pantalla: sin decidir.
