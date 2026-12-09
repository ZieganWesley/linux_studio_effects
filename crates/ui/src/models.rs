use serde::{Deserialize, Serialize};
use std::path::Path;

/// 7-tier hardware scale categories for model selection and performance profiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum HardwareClass {
    Sbc,
    SbcWithGpu,
    #[default]
    Laptop,
    LaptopWithModernIgpuNpu,
    LaptopWithDedicatedGpu,
    DesktopWithIgpuNpu,
    DesktopWithDgpuNpu,
}

impl HardwareClass {
    pub const ALL: [HardwareClass; 7] = [
        HardwareClass::Sbc,
        HardwareClass::SbcWithGpu,
        HardwareClass::Laptop,
        HardwareClass::LaptopWithModernIgpuNpu,
        HardwareClass::LaptopWithDedicatedGpu,
        HardwareClass::DesktopWithIgpuNpu,
        HardwareClass::DesktopWithDgpuNpu,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HardwareClass::Sbc => "SBC",
            HardwareClass::SbcWithGpu => "SBC with GPU",
            HardwareClass::Laptop => "LAPTOP",
            HardwareClass::LaptopWithModernIgpuNpu => "LAPTOP with Modern IGPU (npu)",
            HardwareClass::LaptopWithDedicatedGpu => "LAPTOP with dedicated GPU",
            HardwareClass::DesktopWithIgpuNpu => "DESKTOP with igpu (npu)",
            HardwareClass::DesktopWithDgpuNpu => "DESKTOP with dgpu(npu)",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            HardwareClass::Sbc => "ARM64/RISC-V CPU-only SBC (Raspberry Pi 4/5, Orange Pi)",
            HardwareClass::SbcWithGpu => "SBC with Mali/VideoCore/Jetson GPU acceleration",
            HardwareClass::Laptop => "Standard x86_64/ARM64 CPU-only laptop",
            HardwareClass::LaptopWithModernIgpuNpu => {
                "Modern ultrabook with NPU + iGPU (Core Ultra / Ryzen AI / Snapdragon X)"
            }
            HardwareClass::LaptopWithDedicatedGpu => "Mobile workstation / gaming laptop with dGPU",
            HardwareClass::DesktopWithIgpuNpu => "Desktop APU with integrated GPU & NPU",
            HardwareClass::DesktopWithDgpuNpu => {
                "Full workstation / desktop with discrete GPU + optional NPU"
            }
        }
    }

    /// Best-effort automatic detection from `/proc/cpuinfo`, `/sys/class/drm`, and `/dev/accel`.
    pub fn detect_host() -> Self {
        let is_arm = std::fs::read_to_string("/proc/cpuinfo")
            .map(|s| s.contains("aarch64") || s.contains("ARM") || s.contains("Raspberry Pi"))
            .unwrap_or(false);
        let has_npu = Path::new("/dev/accel").exists()
            || std::fs::read_dir("/sys/class/misc")
                .map(|rd| {
                    rd.flatten()
                        .any(|e| e.file_name().to_string_lossy().contains("npu"))
                })
                .unwrap_or(false);
        let gpu_count = std::fs::read_dir("/dev/dri")
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.file_name().to_string_lossy().starts_with("renderD"))
                    .count()
            })
            .unwrap_or(0);
        let has_battery = Path::new("/sys/class/power_supply/BAT0").exists()
            || Path::new("/sys/class/power_supply/BAT1").exists();

        if is_arm {
            if gpu_count > 0 || has_npu {
                HardwareClass::SbcWithGpu
            } else {
                HardwareClass::Sbc
            }
        } else if has_battery {
            if gpu_count > 1 {
                HardwareClass::LaptopWithDedicatedGpu
            } else if has_npu || gpu_count == 1 {
                HardwareClass::LaptopWithModernIgpuNpu
            } else {
                HardwareClass::Laptop
            }
        } else if gpu_count > 1 {
            HardwareClass::DesktopWithDgpuNpu
        } else {
            HardwareClass::DesktopWithIgpuNpu
        }
    }
}

impl std::fmt::Display for HardwareClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Detailed specification of a model assigned to a feature for a given [`HardwareClass`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierModelSpec {
    pub feature: &'static str,
    pub model_name: &'static str,
    pub file_name: &'static str,
    pub runtime: &'static str,
    pub size_mb: u64,
    pub target_perf: &'static str,
    pub detail: &'static str,
    pub download_url: Option<&'static str>,
}

/// Returns the recommended 6-model profile for the given hardware scale.
pub fn specs_for_class(class: HardwareClass) -> Vec<TierModelSpec> {
    match class {
        HardwareClass::Sbc => vec![
            TierModelSpec {
                feature: "Mic Denoise",
                model_name: "nnnoiseless (RNNoise)",
                file_name: "built-in",
                runtime: "Pure Rust CPU",
                size_mb: 1,
                target_perf: "< 1.5 ms/frame",
                detail: "Built-in 48 kHz RNN weights; zero external .so dependencies",
                download_url: None,
        },
            TierModelSpec {
                feature: "Background Blur",
                model_name: "MediaPipe Selfie Seg (256x144 INT8)",
                file_name: "segmentation.onnx",
                runtime: "ONNX CPU",
                size_mb: 1,
                target_perf: "15-20 fps @ 480p",
                detail: "Ultra-light 106K-param landscape person matte",
                download_url: None,
        },
            TierModelSpec {
                feature: "Auto Framing",
                model_name: "YuNet 2023mar (INT8)",
                file_name: "framing.onnx",
                runtime: "ONNX CPU",
                size_mb: 1,
                target_perf: "20-30 fps",
                detail: "227 KB block-quantized face detector + EMA crop",
                download_url: Some("https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar_int8bq.onnx"),
        },
            TierModelSpec {
                feature: "Eye Contact",
                model_name: "MediaPipe Face Landmark (6-pt INT8)",
                file_name: "eyecontact.onnx",
                runtime: "ONNX CPU",
                size_mb: 3,
                target_perf: "20 fps",
                detail: "Lightweight eye-center landmarks + feathered warp",
                download_url: Some("https://huggingface.co/senty-au/face_landmarks_detector-ONNX/resolve/main/onnx/model.onnx"),
        },
            TierModelSpec {
                feature: "Webcam Upscale",
                model_name: "Lanczos + CAS Sharpen",
                file_name: "built-in",
                runtime: "Pure Rust CPU",
                size_mb: 0,
                target_perf: "< 2.0 ms/frame",
                detail: "Deterministic spatial upscaler; avoids neural thermal throttle",
                download_url: None,
        },
            TierModelSpec {
                feature: "Live Captions",
                model_name: "sherpa-onnx Streaming Zipformer (INT8)",
                file_name: "captions.onnx",
                runtime: "ONNX CPU",
                size_mb: 45,
                target_perf: "< 120 ms chunk",
                detail: "Streaming transducer ASR tuned for ARM64 NEON",
                download_url: None,
        },
        ],
        HardwareClass::SbcWithGpu => vec![
            TierModelSpec {
                feature: "Mic Denoise",
                model_name: "DeepFilterNet3-LL (Split ONNX)",
                file_name: "audio_denoise.onnx",
                runtime: "ONNX CPU (2T)",
                size_mb: 10,
                target_perf: "4-6 ms/frame",
                detail: "48 kHz low-latency speech enhancement",
                download_url: None,
        },
            TierModelSpec {
                feature: "Background Blur",
                model_name: "MediaPipe Selfie Seg (256x256 FP16)",
                file_name: "segmentation.onnx",
                runtime: "ONNX GPU/NPU",
                size_mb: 1,
                target_perf: "30 fps @ 720p",
                detail: "Square portrait matte offloaded to SBC GPU/NPU",
                download_url: None,
        },
            TierModelSpec {
                feature: "Auto Framing",
                model_name: "YuNet 2023mar (FP16)",
                file_name: "framing.onnx",
                runtime: "ONNX GPU/CPU",
                size_mb: 1,
                target_perf: "30+ fps",
                detail: "Sub-3ms face box tracking with smooth zoom",
                download_url: Some("https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx"),
        },
            TierModelSpec {
                feature: "Eye Contact",
                model_name: "MediaPipe Face Landmarker (478-pt)",
                file_name: "eyecontact.onnx",
                runtime: "ONNX GPU",
                size_mb: 5,
                target_perf: "30 fps",
                detail: "478 landmarks + 10 iris points with affine gaze shift",
                download_url: Some("https://huggingface.co/senty-au/face_landmarks_detector-ONNX/resolve/main/onnx/model.onnx"),
        },
            TierModelSpec {
                feature: "Webcam Upscale",
                model_name: "FSRCNN-x2 Compact",
                file_name: "upscaler.onnx",
                runtime: "wgpu / ONNX GPU",
                size_mb: 2,
                target_perf: "30 fps @ 720p",
                detail: "Fast 2x neural super-resolution on Mali/VideoCore GPU",
                download_url: None,
        },
            TierModelSpec {
                feature: "Live Captions",
                model_name: "Moonshine Tiny (INT8 ONNX)",
                file_name: "captions.onnx",
                runtime: "ONNX CPU/GPU",
                size_mb: 190,
                target_perf: "< 100 ms",
                detail: "Variable-length edge ASR (5x faster than Whisper)",
                download_url: None,
        },
        ],
        HardwareClass::Laptop => vec![
            TierModelSpec {
                feature: "Mic Denoise",
                model_name: "DeepFilterNet3-LL (Split ONNX)",
                file_name: "audio_denoise.onnx",
                runtime: "ONNX CPU",
                size_mb: 10,
                target_perf: "~3.3 ms/frame",
                detail: "Full-band 48 kHz voice focus within 10 ms budget",
                download_url: None,
        },
            TierModelSpec {
                feature: "Background Blur",
                model_name: "MediaPipe Selfie Seg (256x256 FP32)",
                file_name: "segmentation.onnx",
                runtime: "ONNX CPU",
                size_mb: 1,
                target_perf: "30 fps @ 720p",
                detail: "Low-power CPU portrait segmentation for battery life",
                download_url: None,
        },
            TierModelSpec {
                feature: "Auto Framing",
                model_name: "YuNet 2023mar (FP32)",
                file_name: "framing.onnx",
                runtime: "ONNX CPU",
                size_mb: 1,
                target_perf: "60+ fps",
                detail: "AVX2-accelerated face tracking + hysteresis",
                download_url: Some("https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx"),
        },
            TierModelSpec {
                feature: "Eye Contact",
                model_name: "MediaPipe Face Landmarker (478-pt)",
                file_name: "eyecontact.onnx",
                runtime: "ONNX CPU",
                size_mb: 5,
                target_perf: "30 fps",
                detail: "Iris tracking + feathered TPS gaze redirection",
                download_url: Some("https://huggingface.co/senty-au/face_landmarks_detector-ONNX/resolve/main/onnx/model.onnx"),
        },
            TierModelSpec {
                feature: "Webcam Upscale",
                model_name: "Lanczos + Laplacian CAS",
                file_name: "built-in",
                runtime: "Pure Rust CPU",
                size_mb: 0,
                target_perf: "< 1.5 ms/frame",
                detail: "Zero-GPU spatial upscale preserving laptop battery",
                download_url: None,
        },
            TierModelSpec {
                feature: "Live Captions",
                model_name: "Moonshine Tiny (ONNX)",
                file_name: "captions.onnx",
                runtime: "ONNX CPU",
                size_mb: 190,
                target_perf: "< 80 ms",
                detail: "Low-overhead English/multilingual streaming captions",
                download_url: None,
        },
        ],
        HardwareClass::LaptopWithModernIgpuNpu => vec![
            TierModelSpec {
                feature: "Mic Denoise",
                model_name: "DeepFilterNet3-LL (Split ONNX)",
                file_name: "audio_denoise.onnx",
                runtime: "ONNX NPU/CPU",
                size_mb: 10,
                target_perf: "~2.0 ms/frame",
                detail: "Offloaded to NPU/low-power island for minimal CPU draw",
                download_url: None,
        },
            TierModelSpec {
                feature: "Background Blur",
                model_name: "MODNet Webcam (512x512 FP16)",
                file_name: "segmentation.onnx",
                runtime: "ONNX NPU/iGPU",
                size_mb: 25,
                target_perf: "30+ fps @ 1080p",
                detail: "Trimap-free hair & shoulder portrait matting",
                download_url: None,
        },
            TierModelSpec {
                feature: "Auto Framing",
                model_name: "YuNet 2023mar Dynamic",
                file_name: "framing.onnx",
                runtime: "ONNX NPU/iGPU",
                size_mb: 1,
                target_perf: "60+ fps",
                detail: "Dynamic-shape NPU face detection",
                download_url: Some("https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx"),
        },
            TierModelSpec {
                feature: "Eye Contact",
                model_name: "MediaPipe Face Landmarker (478-pt)",
                file_name: "eyecontact.onnx",
                runtime: "ONNX NPU",
                size_mb: 5,
                target_perf: "60 fps",
                detail: "478-pt mesh + 10 iris points + smooth TPS warp",
                download_url: Some("https://huggingface.co/senty-au/face_landmarks_detector-ONNX/resolve/main/onnx/model.onnx"),
        },
            TierModelSpec {
                feature: "Webcam Upscale",
                model_name: "Real-ESRGAN General x4v3 (outscale=2)",
                file_name: "upscaler.onnx",
                runtime: "wgpu / ONNX iGPU",
                size_mb: 5,
                target_perf: "30 fps @ 1080p",
                detail: "Compact neural restoration on modern iGPU",
                download_url: None,
        },
            TierModelSpec {
                feature: "Live Captions",
                model_name: "Moonshine Base (ONNX)",
                file_name: "captions.onnx",
                runtime: "ONNX NPU/iGPU",
                size_mb: 400,
                target_perf: "< 60 ms",
                detail: "Higher-accuracy multilingual streaming ASR on NPU",
                download_url: None,
        },
        ],
        HardwareClass::LaptopWithDedicatedGpu => vec![
            TierModelSpec {
                feature: "Mic Denoise",
                model_name: "DeepFilterNet3-LL (Split ONNX)",
                file_name: "audio_denoise.onnx",
                runtime: "ONNX dGPU/CPU",
                size_mb: 10,
                target_perf: "< 1.5 ms/frame",
                detail: "48 kHz studio speech enhancement",
                download_url: None,
        },
            TierModelSpec {
                feature: "Background Blur",
                model_name: "MODNet Photographic (512x512 FP16)",
                file_name: "segmentation.onnx",
                runtime: "ONNX dGPU",
                size_mb: 25,
                target_perf: "60 fps @ 1080p",
                detail: "High-precision portrait alpha matting",
                download_url: None,
        },
            TierModelSpec {
                feature: "Auto Framing",
                model_name: "YuNet 2023mar Dynamic (FP16)",
                file_name: "framing.onnx",
                runtime: "ONNX dGPU",
                size_mb: 1,
                target_perf: "120+ fps",
                detail: "Instant multi-face detection & smooth tracking",
                download_url: Some("https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx"),
        },
            TierModelSpec {
                feature: "Eye Contact",
                model_name: "MediaPipe Face Landmarker (478-pt)",
                file_name: "eyecontact.onnx",
                runtime: "ONNX dGPU",
                size_mb: 5,
                target_perf: "60+ fps",
                detail: "Full iris mesh + GazeLock TPS correction",
                download_url: Some("https://huggingface.co/senty-au/face_landmarks_detector-ONNX/resolve/main/onnx/model.onnx"),
        },
            TierModelSpec {
                feature: "Webcam Upscale",
                model_name: "Real-ESRGAN General x4v3 (FP16)",
                file_name: "upscaler.onnx",
                runtime: "wgpu / ONNX dGPU",
                size_mb: 5,
                target_perf: "60 fps @ 1080p",
                detail: "Neural denoise + super-resolution on mobile dGPU",
                download_url: None,
        },
            TierModelSpec {
                feature: "Live Captions",
                model_name: "Moonshine Base (FP16 ONNX)",
                file_name: "captions.onnx",
                runtime: "ONNX dGPU",
                size_mb: 400,
                target_perf: "< 40 ms",
                detail: "Real-time low-jitter multilingual captions",
                download_url: None,
        },
        ],
        HardwareClass::DesktopWithIgpuNpu => vec![
            TierModelSpec {
                feature: "Mic Denoise",
                model_name: "DeepFilterNet3-LL (Split ONNX)",
                file_name: "audio_denoise.onnx",
                runtime: "ONNX NPU/CPU",
                size_mb: 10,
                target_perf: "< 2.0 ms/frame",
                detail: "48 kHz speech enhancement with zero thermal throttling",
                download_url: None,
        },
            TierModelSpec {
                feature: "Background Blur",
                model_name: "MODNet Webcam (512x512 FP16)",
                file_name: "segmentation.onnx",
                runtime: "ONNX NPU/iGPU",
                size_mb: 25,
                target_perf: "45+ fps @ 1080p",
                detail: "Sustained desktop TDP trimap-free portrait matting",
                download_url: None,
        },
            TierModelSpec {
                feature: "Auto Framing",
                model_name: "YuNet 2023mar Dynamic",
                file_name: "framing.onnx",
                runtime: "ONNX NPU/iGPU",
                size_mb: 1,
                target_perf: "90+ fps",
                detail: "Dynamic-resolution face detection",
                download_url: Some("https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx"),
        },
            TierModelSpec {
                feature: "Eye Contact",
                model_name: "MediaPipe Face Landmarker (478-pt)",
                file_name: "eyecontact.onnx",
                runtime: "ONNX NPU",
                size_mb: 5,
                target_perf: "60 fps",
                detail: "478-pt mesh + iris TPS gaze redirection",
                download_url: Some("https://huggingface.co/senty-au/face_landmarks_detector-ONNX/resolve/main/onnx/model.onnx"),
        },
            TierModelSpec {
                feature: "Webcam Upscale",
                model_name: "Real-ESRGAN General x4v3 (outscale=2)",
                file_name: "upscaler.onnx",
                runtime: "wgpu / ONNX iGPU",
                size_mb: 5,
                target_perf: "30-45 fps @ 1080p",
                detail: "Desktop iGPU neural upscaling",
                download_url: None,
        },
            TierModelSpec {
                feature: "Live Captions",
                model_name: "Moonshine Base (ONNX)",
                file_name: "captions.onnx",
                runtime: "ONNX NPU/CPU",
                size_mb: 400,
                target_perf: "< 50 ms",
                detail: "Multilingual streaming transcription",
                download_url: None,
        },
        ],
        HardwareClass::DesktopWithDgpuNpu => vec![
            TierModelSpec {
                feature: "Mic Denoise",
                model_name: "DeepFilterNet3-LL (Split ONNX)",
                file_name: "audio_denoise.onnx",
                runtime: "ONNX NPU/dGPU",
                size_mb: 10,
                target_perf: "< 1.0 ms/frame",
                detail: "48 kHz studio voice isolation",
                download_url: None,
        },
            TierModelSpec {
                feature: "Background Blur",
                model_name: "MODNet Photographic (512x512 FP32)",
                file_name: "segmentation.onnx",
                runtime: "ONNX dGPU",
                size_mb: 25,
                target_perf: "60+ fps @ 1440p",
                detail: "Full-precision hair-strand portrait matting",
                download_url: None,
        },
            TierModelSpec {
                feature: "Auto Framing",
                model_name: "YuNet 2023mar Dynamic (FP32)",
                file_name: "framing.onnx",
                runtime: "ONNX dGPU",
                size_mb: 1,
                target_perf: "120+ fps",
                detail: "Ultra-low-latency face tracking",
                download_url: Some("https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx"),
        },
            TierModelSpec {
                feature: "Eye Contact",
                model_name: "MediaPipe Face Landmarker (478-pt)",
                file_name: "eyecontact.onnx",
                runtime: "ONNX dGPU/NPU",
                size_mb: 5,
                target_perf: "60+ fps",
                detail: "Full-precision iris tracking + GazeLock",
                download_url: Some("https://huggingface.co/senty-au/face_landmarks_detector-ONNX/resolve/main/onnx/model.onnx"),
        },
            TierModelSpec {
                feature: "Webcam Upscale",
                model_name: "Real-ESRGAN x2plus / General x4v3",
                file_name: "upscaler.onnx",
                runtime: "wgpu / ONNX dGPU",
                size_mb: 64,
                target_perf: "60 fps @ 1440p/4K",
                detail: "Maximum-quality neural super-resolution",
                download_url: None,
        },
            TierModelSpec {
                feature: "Live Captions",
                model_name: "Moonshine Base / Distil-Whisper",
                file_name: "captions.onnx",
                runtime: "ONNX dGPU",
                size_mb: 400,
                target_perf: "< 30 ms",
                detail: "Instant workstation-grade multilingual ASR",
                download_url: None,
        },
        ],
    }
}
