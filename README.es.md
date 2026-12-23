# RUNE — Asistente de IA local

🇺🇸 [**English**](./README.md) | 🇪🇸 [**Español**](./README.es.md)

RUNE es un asistente de IA 100 % local para Windows, escrito en Rust con un motor ggml/llama-cpp acelerado por Vulkan y una interfaz pixel-art con eframe/egui. Todo se ejecuta en tu máquina: nada de nube, nada de telemetría, nada que dependa de servicios externos más allá de tu GPU.

[![Rust](https://img.shields.io/badge/rust-1.85+-orange?logo=rust)](https://www.rust-lang.org/)
[![Vulkan](https://img.shields.io/badge/Vulkan-1.3-blue?logo=vulkan)](https://www.vulkan.org/)
[![egui](https://img.shields.io/badge/egui-0.31-purple)](https://github.com/emilk/egui)
[![llama-cpp](https://img.shields.io/badge/llama--cpp-2-green)](https://github.com/ggerganov/llama.cpp)
[![Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](./LICENSE)
[![Windows](https://img.shields.io/badge/platform-Windows%2011-blue?logo=windows)](https://www.microsoft.com/windows)

## GGUF ajustados y manifiestos (compilación local nueva)

RUNE admite los GGUF del cuaderno [finetune_rune_colab.ipynb](scripts/finetune_rune_colab.ipynb). Cuando falta un modelo, consulta el repositorio oficial del perfil, fija una revisión Git y obtiene `rune-alpha.manifest.json` o `rune-pro.manifest.json` y los pesos desde esa misma revisión. Comprueba perfil, nombre, arquitectura admitida, tamaño y SHA-256. Solo un HTTP 404 del manifiesto permite usar el tamaño/hash históricos; un manifiesto inválido o un fallo de red no desactiva la verificación. La confianza procede del repositorio oficial y HTTPS: el manifiesto no es una firma independiente.

- **Modelos ya presentes:** no se reemplazan automáticamente. Para sustituirlos con backup usa [actualizar_modelo_local.ps1](scripts/actualizar_modelo_local.ps1), con RUNE cerrado. El actualizador no actualiza el ejecutable.
- **Arquitectura real:** se lee `general.architecture` del GGUF. Solo los modelos MoE reciben el override de expertos CPU/RAM; PRO denso no lo recibe. Se admiten `qwen3`, `qwen35` y `qwen35moe`.
- **Contexto inicial:** RUNE ALPHA usa 204800 tokens (200K) y RUNE PRO 131072 (128K), siempre limitados por el GGUF. La interfaz muestra la configuración cargada; no inventa 128K para un modelo que declara menos. Entrenar a 4096 no valida calidad con contexto largo.
- **Ajustes opcionales:** `RUNE_CONTEXT_TOKENS` (2048 hasta el contexto nativo, máximo 262144) y `RUNE_GPU_LAYERS` (0–999, por defecto 99 solicitadas). Son solicitudes, no garantía de que quepan en VRAM. Reinicia RUNE tras cambiarlos.
- **Distribución:** recompila cliente e instalador una vez para instalar este soporte. Las futuras versiones publicadas con manifiesto no necesitan recompilar por cada nuevo hash. Los clientes antiguos siguen usando hashes fijos y deben actualizarse. No se han publicado automáticamente estos cambios.

Ejemplo para iniciar una sesión con menos capas GPU (desde la raíz):

```powershell
$env:RUNE_GPU_LAYERS = '16'; .\target\release\rune.exe
```

## Características

- **100 % local** — el modelo corre en tu hardware; nada sale de tu máquina.
- **Inferencia por GPU con Vulkan** (AMD / NVIDIA / Intel) vía llama-cpp-2; 99 capas solicitadas por defecto, ajustables según el modelo y la VRAM.
- **Perfiles duales `[ ALPHA | PRO ]`** — cambia desde el conmutador pixel art del panel del núcleo:
  - **RUNE ALPHA** (`models/rune-alpha.gguf`): original o ajustado, 200K de contexto por defecto (`RUNE ALPHA · 200K`), caché KV Q4_0, lote 512.
  - **RUNE PRO** (`models/rune-pro.gguf`): MoE histórico o denso ajustado, 128K de contexto por defecto (`RUNE PRO · 128K`), caché KV Q4_0, lote 512. Los ajustes de expertos CPU/RAM y núcleos físicos se aplican solo si el GGUF es MoE.
- **Advertencia de modelo pesado** — al seleccionar RUNE PRO sin su modelo descargado aparece un panel de advertencia bilingüe con borde ámbar/rojo pixel art y los requisitos reales; la descarga solo comienza tras confirmar.
- **Identidad natural** — el system prompt se adapta al perfil activo (RUNE ALPHA o RUNE PRO). El modelo responde con naturalidad sin repetir su nombre en cada mensaje, y solo se presenta cuando le preguntan; la identidad está protegida con `logit_bias`.
- **Interfaz pixel-art** — mascota gatito cósmico animada en seis fotogramas, estilo cabina VA-11 Hall-A, marcos pixel y fondo de estrellas moteado.
- **Interfaz bilingüe** — cambio de idioma `[ ES | EN ]` en tiempo real en el HUD y en el instalador; system prompt y etiquetas localizados.
- **Instalador personalizado** — `RUNE-Setup.exe` con flujo de 3 pasos (Configurar → Instalando → Completado), accesos directos en Inicio y Escritorio, diseño portable.
- **Portable por diseño** — todos los datos (memoria, logs, caché de Cargo, assets, área de trabajo) quedan dentro del directorio del ejecutable usando rutas relativas; nada se escribe en `C:\`.

## Requisitos (estilo Steam)

### RUNE ALPHA (por defecto, descarga ~2,9 GB)

| Componente | Mínimo | Recomendado |
|------------|--------|-------------|
| Sistema | Windows 10 / 11 (64-bit) | Windows 11 (64-bit) |
| RAM | 8 GB | 16–32 GB |
| GPU | Vulkan 1.1, 4 GB VRAM | Vulkan 1.3, 8 GB VRAM (NVIDIA RTX / AMD Radeon / Intel Arc) |
| Disco | 4 GB libres | 6 GB libres (modelo + instalador) |
| CPU | x86-64, 4 núcleos | x86-64, 8+ núcleos |

### PRO MoE histórico — estimaciones, no medidas para PRO denso

Las cifras siguientes describen los pesos históricos (~16,9 GB), no los GGUF ajustados del cuaderno. Tamaño, contexto y memoria dependen de cada versión; 8 GB de VRAM no garantizan carga ni inferencia. El manifiesto publicado determina el tamaño real de descarga.

> ⚠ **ADVERTENCIA — MODELO PESADO (~17 GB):** RUNE PRO requiere al menos **24–32 GB de RAM**, una **GPU Vulkan con 8 GB de VRAM** y **~22 GB de espacio libre en disco**.

| Componente | Mínimo | Recomendado |
|------------|--------|-------------|
| Sistema | Windows 10 / 11 (64-bit) | Windows 11 (64-bit) |
| RAM | 24 GB | 32 GB |
| GPU | Vulkan 1.1+, 8 GB VRAM (atención y caché KV) | Vulkan 1.3, 8 GB+ VRAM |
| Disco | ~22 GB libres | ~24 GB libres |
| CPU | x86-64, 8 núcleos (los expertos MoE corren en CPU/RAM) | x86-64, 8+ núcleos físicos |

RUNE PRO mantiene las capas de atención y la caché KV en la GPU y descarga los tensores de mezcla de expertos (`.*_exps.*`) a la RAM del sistema usando `tensor_buft_overrides` (`add_cpu_moe_override` en llama-cpp-2). Es un modelo mucho más pesado que RUNE ALPHA.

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

1. Ejecuta `rune.exe` (o el acceso directo de Inicio). RUNE arranca con el perfil **ALPHA** y, si falta `models/rune-alpha.gguf`, inicia su descarga automáticamente.
2. Usa el conmutador pixel art `[ ALPHA | PRO ]` del panel del núcleo para cambiar de perfil.
3. Si seleccionas **PRO** sin `models/rune-pro.gguf`, aparece el panel de advertencia de modelo pesado; confirma con `[ Continuar descarga ]` para iniciar la descarga de ~17 GB, o selecciona un GGUF local con `[ Elegir GGUF ]`.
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
│   ├── config.rs           # Perfiles, constantes del motor, rutas en tiempo de ejecución, system prompt
│   ├── brain.rs            # Hilo del motor de inferencia (perfiles ALPHA / PRO)
│   ├── tools.rs            # Ejecución de herramientas locales
│   ├── ui.rs               # Interfaz pixel-art con eframe/egui, conmutador [ ALPHA | PRO ]
│   └── model_setup.rs      # Descarga/selección local de GGUF por perfil
├── scripts/                # Scripts auxiliares para marcar el GGUF
│   ├── brand_rune_pro.py   # Reescritura segura de metadatos RUNE PRO + verificación
│   └── brand_rune_pro.ps1  # Envoltorio de PowerShell
├── installer/              # Código fuente de RUNE-Setup.exe (crate aparte)
│   ├── Cargo.toml
│   ├── build.rs
│   └── src/main.rs
├── assets/                 # logo.png, sprites del gato, rune.ico (generado por build.rs)
├── models/                 # rune-alpha.gguf / rune-pro.gguf (excluidos de git)
├── data/                   # Memoria persistente (excluido de git)
├── logs/                   # Logs del motor (excluido de git)
├── workspace/              # Directorio de trabajo del usuario (excluido de git)
├── LICENSE                 # Apache 2.0
├── NOTICE                  # Atribuciones de terceros
├── README.md               # Este archivo (inglés)
└── README.es.md            # Versión en español
```

## Licencia

RUNE está bajo la Licencia Apache 2.0. Consulta [`LICENSE`](./LICENSE) y [`NOTICE`](./NOTICE) para las atribuciones de terceros (modelos base Qwen / Alibaba Cloud de RUNE ALPHA y RUNE PRO, cuantización de Unsloth).

## Contribuciones

Las pull requests son bienvenidas. Por favor, abre un issue primero para discutir cambios importantes.

## Descargo de responsabilidad

RUNE es un asistente local de razonamiento y programación. Puede generar información incorrecta o incompleta. Siempre verifica salidas críticas. Los autores no se hacen responsables del uso del software.
