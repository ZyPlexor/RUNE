# RUNE — Asistente de IA local

🇺🇸 [**English**](./README.md) | 🇪🇸 [**Español**](./README.es.md)

RUNE es un asistente de IA 100 % local para Windows, escrito en Rust con un motor ggml/llama-cpp acelerado por Vulkan y una interfaz pixel-art con eframe/egui. Todo se ejecuta en tu máquina: nada de nube, nada de telemetría, nada que dependa de servicios externos más allá de tu GPU.

[![Rust](https://img.shields.io/badge/rust-1.85+-orange?logo=rust)](https://www.rust-lang.org/)
[![Vulkan](https://img.shields.io/badge/Vulkan-1.3-blue?logo=vulkan)](https://www.vulkan.org/)
[![egui](https://img.shields.io/badge/egui-0.31-purple)](https://github.com/emilk/egui)
[![llama-cpp](https://img.shields.io/badge/llama--cpp-2-green)](https://github.com/ggerganov/llama.cpp)
[![Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](./LICENSE)
[![Windows](https://img.shields.io/badge/platform-Windows%2011-blue?logo=windows)](https://www.microsoft.com/windows)

## Características

- **100 % local** — el modelo corre en tu hardware; nada sale de tu máquina.
- **Inferencia por GPU con Vulkan** (AMD / NVIDIA / Intel) vía llama-cpp-2, las 99 capas en VRAM.
- **Contexto de 200K tokens** sin escalado YaRN, caché KV Q4_0, atención flash y lotes de 512.
- **RUNE ALPHA 4B** — modelo GGUF con metadatos personalizados de RUNE, distribuido vía instalador.
- **Interfaz pixel-art** — mascota gatito cósmico animada en seis fotogramas, estilo cabina VA-11 Hall-A, marcos pixel y fondo de estrellas moteado.
- **Interfaz bilingüe** — cambio de idioma `[ ES | EN ]` en tiempo real en el HUD y en el instalador; system prompt y etiquetas localizados.
- **Instalador personalizado** — `RUNE-Setup.exe` con flujo de 3 pasos (Configurar → Instalando → Completado), accesos directos en Inicio y Escritorio, diseño portable.
- **Portable por diseño** — todos los datos (memoria, logs, caché de Cargo, assets, área de trabajo) quedan dentro del directorio del ejecutable usando rutas relativas; nada se escribe en `C:\`.

## Requisitos (estilo Steam)

| Componente | Mínimo | Recomendado |
|------------|--------|-------------|
| Sistema | Windows 10 / 11 (64-bit) | Windows 11 (64-bit) |
| RAM | 8 GB | 16–32 GB |
| GPU | Vulkan 1.1, 4 GB VRAM | Vulkan 1.3, 8 GB VRAM (NVIDIA RTX / AMD Radeon / Intel Arc) |
| Disco | 4 GB libres | 6 GB libres (modelo + instalador) |
| CPU | x86-64, 4 núcleos | x86-64, 8+ núcleos |

## Instalación

### Opción 1: Instalador (recomendado)

Descarga `RUNE-Setup.exe` desde la página de [Releases](../../releases), ejecútalo y sigue los 3 pasos:

1. **Configurar** — elige la carpeta de instalación (por defecto `%LOCALAPPDATA%\Programs\RUNE`) y el idioma (ES/EN).
2. **Instalando** — extrae `rune.exe` y crea accesos directos en Inicio y Escritorio.
3. **Completado** — inicia RUNE desde el acceso directo.

### Opción 2: Desde el código fuente

```bash
# Clonar el repositorio
git clone https://github.com/your-org/RUNE.git
cd RUNE

# Configurar la ruta local del SDK de Vulkan esperada por compilar.ps1
# (ajusta .tools\vulkan-sdk a tu instalación)

# Compilar
.\compilar.ps1

# El binario aparece en target/release/rune.exe
# El instalador aparece en target/release/RUNE-Setup.exe y se copia a dist\
```

## Primer lanzamiento

1. Coloca tu modelo GGUF de RUNE ALPHA en `models/rune-alpha.gguf`.
2. Ejecuta `rune.exe` (o el acceso directo de Inicio).
3. Si falta el modelo, la pantalla "GGUF model missing" te permite descargarlo o seleccionar un archivo GGUF local.
4. Cambia el idioma de la interfaz con `[ ES | EN ]` en el HUD superior.

## Estructura del proyecto

```
RUNE/
├── Cargo.toml              # Manifiesto de Rust (rune.exe)
├── Cargo.lock
├── build.rs                # Incrusta assets/rune.ico como ícono de Windows
├── compilar.ps1            # Script de compilación (CARGO_HOME, VULKAN_SDK, etc.)
├── src/                    # Código fuente de la aplicación
│   ├── main.rs
│   ├── config.rs           # Constantes del motor, rutas en tiempo de ejecución, system prompt
│   ├── brain.rs            # Hilo del motor de inferencia
│   ├── tools.rs            # Ejecución de herramientas locales
│   ├── ui.rs               # Interfaz pixel-art con eframe/egui
│   └── model_setup.rs      # Descarga/selección local de GGUF
├── installer/              # Código fuente de RUNE-Setup.exe (crate aparte)
│   ├── Cargo.toml
│   ├── build.rs
│   └── src/main.rs
├── assets/                 # logo.png, sprites del gato, rune.ico (generado por build.rs)
├── models/                 # Pesos GGUF van aquí (excluidos de git)
├── data/                   # Memoria persistente (excluido de git)
├── logs/                   # Logs del motor (excluido de git)
├── workspace/              # Directorio de trabajo del usuario (excluido de git)
├── LICENSE                 # Apache 2.0
├── NOTICE                  # Atribuciones de terceros
├── README.md               # Este archivo (inglés)
└── README.es.md            # Versión en español
```

## Licencia

RUNE está bajo la Licencia Apache 2.0. Consulta [`LICENSE`](./LICENSE) y [`NOTICE`](./NOTICE) para las atribuciones de terceros (modelo base Qwen / Alibaba Cloud, cuantización de Unsloth).

## Contribuciones

Las pull requests son bienvenidas. Por favor, abre un issue primero para discutir cambios importantes.

## Descargo de responsabilidad

RUNE es un asistente local de razonamiento y programación. Puede generar información incorrecta o incompleta. Siempre verifica salidas críticas. Los autores no se hacen responsables del uso del software.
