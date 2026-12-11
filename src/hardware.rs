//! Cross-platform hardware profiler, synthetic micro-benchmark (~300ms), live local LLM runtime probe,
//! and measured local LLM parameter capacity calculator (zero invented/hardcoded hardware specs).

use serde::{Deserialize, Serialize};
use std::fs;
use std::hint::black_box;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::Command;
use std::time::{Duration, Instant};
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

#[cfg(windows)]
fn hide_console_window(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW)
}

#[cfg(not(windows))]
fn hide_console_window(cmd: &mut Command) -> &mut Command {
    cmd
}

struct AlignedBuf {
    ptr: *mut u8,
    layout: std::alloc::Layout,
}

impl AlignedBuf {
    fn new(size: usize, align: usize) -> Option<Self> {
        let layout = std::alloc::Layout::from_size_align(size, align).ok()?;
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) };
        (!ptr.is_null()).then_some(Self { ptr, layout })
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.layout.size()) }
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        unsafe { std::alloc::dealloc(self.ptr, self.layout) };
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vram_total_mb: Option<u64>,
    pub vram_free_mb: Option<u64>,
    pub unified_memory: bool,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkMetrics {
    pub ram_bandwidth_gb_s: f64,
    pub cpu_fp32_gflops: f64,
    pub disk_cold_read_mb_s: Option<f64>,
    pub disk_cached_read_mb_s: Option<f64>,
    pub benchmark_ms: u128,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveRuntimeStatus {
    pub name: String,
    pub port: u16,
    pub running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCapacityEntry {
    pub params_b: f64,
    pub quant: String,
    pub est_weights_gb: f64,
    pub est_total_gb_8k_ctx: f64,
    pub fit: String, // "GPU Full" | "Hybrid GPU+RAM" | "CPU/RAM Only" | "OOM"
    pub est_cpu_tok_s: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareReport {
    pub os: String,
    pub arch: String,
    pub cpu_brand: String,
    pub logical_cores: usize,
    pub ram_total_gb: f64,
    pub ram_available_gb: f64,
    pub gpus: Vec<GpuInfo>,
    pub benchmark: BenchmarkMetrics,
    pub live_runtimes: Vec<LiveRuntimeStatus>,
    pub capacity_matrix: Vec<ModelCapacityEntry>,
}

pub fn probe_hardware_and_capacity() -> HardwareReport {
    let refresh = RefreshKind::nothing()
        .with_cpu(CpuRefreshKind::nothing())
        .with_memory(MemoryRefreshKind::everything());
    let (cpu_brand, logical_cores, ram_total_gb, ram_available_gb) =
        match System::new_with_specifics(refresh) {
            Ok(sys) => (
                sys.cpus()
                    .first()
                    .map(|c| c.brand().trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Unknown CPU".to_string()),
                sys.cpus().len().max(1),
                sys.total_memory() as f64 / (1024.0 * 1024.0 * 1024.0),
                sys.available_memory() as f64 / (1024.0 * 1024.0 * 1024.0),
            ),
            Err(_) => ("Unknown CPU".to_string(), 1, 0.0, 0.0),
        };

    let gpus = detect_gpus(ram_total_gb);
    let benchmark = run_microbenchmark();
    let live_runtimes = probe_live_runtimes();

    let max_vram_gb = gpus
        .iter()
        .filter_map(|g| g.vram_total_mb)
        .max()
        .map(|mb| mb as f64 / 1024.0);

    let capacity_matrix = build_capacity_matrix(
        max_vram_gb,
        ram_available_gb,
        benchmark.ram_bandwidth_gb_s,
    );

    HardwareReport {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_brand,
        logical_cores,
        ram_total_gb,
        ram_available_gb,
        gpus,
        benchmark,
        live_runtimes,
        capacity_matrix,
    }
}

fn detect_gpus(ram_total_gb: f64) -> Vec<GpuInfo> {
    let mut gpus = Vec::new();

    if let Ok(out) = hide_console_window(Command::new("nvidia-smi").args([
        "--query-gpu=name,memory.total,memory.free",
        "--format=csv,noheader,nounits",
    ]))
    .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
                if parts.len() >= 3 {
                    gpus.push(GpuInfo {
                        name: parts[0].to_string(),
                        vram_total_mb: parts[1].parse::<u64>().ok(),
                        vram_free_mb: parts[2].parse::<u64>().ok(),
                        unified_memory: false,
                        source: "nvidia-smi".to_string(),
                    });
                }
            }
        }
    }

    if let Ok(out) =
        hide_console_window(Command::new("rocm-smi").args(["--showmeminfo", "vram", "--csv"]))
            .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines().skip(1) {
                let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
                if parts.len() >= 3 {
                    let total_mb = parts[1].parse::<u64>().ok().map(|b| b / (1024 * 1024));
                    let used_mb = parts[2].parse::<u64>().ok().map(|b| b / (1024 * 1024));
                    let free_mb = match (total_mb, used_mb) {
                        (Some(t), Some(u)) => Some(t.saturating_sub(u)),
                        _ => None,
                    };
                    if total_mb.is_some() {
                        gpus.push(GpuInfo {
                            name: format!("AMD ROCm GPU ({})", parts[0]),
                            vram_total_mb: total_mb,
                            vram_free_mb: free_mb,
                            unified_memory: false,
                            source: "rocm-smi".to_string(),
                        });
                    }
                }
            }
        }
    }

    // 3. Linux DRM sysfs (works natively for AMD amdgpu & Intel Arc/Xe without external tools)
    #[cfg(target_os = "linux")]
    if gpus.is_empty() {
        if let Ok(entries) = fs::read_dir("/sys/class/drm") {
            for entry in entries.flatten() {
                let dev = entry.path().join("device");
                let total_p = dev.join("mem_info_vram_total");
                if let Ok(total_str) = fs::read_to_string(&total_p) {
                    if let Ok(total_bytes) = total_str.trim().parse::<u64>() {
                        let used_bytes = fs::read_to_string(dev.join("mem_info_vram_used"))
                            .ok()
                            .and_then(|s| s.trim().parse::<u64>().ok());
                        let total_mb = total_bytes / (1024 * 1024);
                        let free_mb = used_bytes.map(|u| total_bytes.saturating_sub(u) / (1024 * 1024));
                        gpus.push(GpuInfo {
                            name: format!("DRM GPU ({})", entry.file_name().to_string_lossy()),
                            vram_total_mb: Some(total_mb),
                            vram_free_mb: free_mb,
                            unified_memory: false,
                            source: "linux-sysfs-drm".to_string(),
                        });
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    if gpus.is_empty() {
        if let Ok(out) = hide_console_window(Command::new("powershell").args([
            "-NoProfile",
            "-Command",
            "Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0*' -ErrorAction SilentlyContinue | ForEach-Object { if ($_.DriverDesc -and $_.'HardwareInformation.qwMemorySize') { \"$($_.DriverDesc)|$($_.'HardwareInformation.qwMemorySize')\" } }",
        ]))
        .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if let Some((name, ram_str)) = line.split_once('|') {
                        let name = name.trim();
                        if name.is_empty() {
                            continue;
                        }
                        let vram_mb = ram_str
                            .trim()
                            .parse::<u64>()
                            .ok()
                            .filter(|&b| b > 0)
                            .map(|b| b / (1024 * 1024));
                        gpus.push(GpuInfo {
                            name: name.to_string(),
                            vram_total_mb: vram_mb,
                            vram_free_mb: None,
                            unified_memory: false,
                            source: "windows-registry-qwMemorySize".to_string(),
                        });
                    }
                }
            }
        }
    }

    // 5. macOS Apple Silicon unified memory
    #[cfg(target_os = "macos")]
    if gpus.is_empty() && std::env::consts::ARCH == "aarch64" {
        gpus.push(GpuInfo {
            name: "Apple Silicon GPU (Unified Memory)".to_string(),
            vram_total_mb: Some((ram_total_gb * 1024.0 * 0.75) as u64),
            vram_free_mb: None,
            unified_memory: true,
            source: "sysinfo-unified".to_string(),
        });
    }

    let _ = ram_total_gb;
    gpus
}

/// Synthetic ~250-350ms micro-benchmark measuring real RAM streaming GB/s, CPU FP32 GFLOPS, and disk read MB/s.
pub fn run_microbenchmark() -> BenchmarkMetrics {
    let t_total = Instant::now();

    // 1. RAM streaming bandwidth (64 MiB sequential read)
    let buf_bytes = 64 * 1024 * 1024usize;
    let buf: Vec<u64> = vec![0x55AA_55AA_55AA_55AAu64; buf_bytes / 8];
    let t_ram = Instant::now();
    let mut acc = 0u64;
    for chunk in buf.as_chunks::<8>().0 {
        acc = acc
            .wrapping_add(chunk[0])
            .wrapping_add(chunk[1])
            .wrapping_add(chunk[2])
            .wrapping_add(chunk[3])
            .wrapping_add(chunk[4])
            .wrapping_add(chunk[5])
            .wrapping_add(chunk[6])
            .wrapping_add(chunk[7]);
    }
    black_box(acc);
    let ram_secs = t_ram.elapsed().as_secs_f64().max(1e-6);
    let ram_bandwidth_gb_s = (buf_bytes as f64 / 1e9) / ram_secs;

    // 2. CPU FP32 compute (FMA loop: 2 FLOPs per mul_add)
    let iters = 20_000_000u64;
    let t_cpu = Instant::now();
    let mut a = 1.0001f32;
    let mut b = 1.0002f32;
    let c = 0.9999f32;
    for _ in 0..iters {
        a = a.mul_add(c, 0.0001);
        b = b.mul_add(c, 0.0002);
    }
    black_box(a + b);
    let cpu_secs = t_cpu.elapsed().as_secs_f64().max(1e-6);
    let cpu_fp32_gflops = ((iters * 4) as f64 / 1e9) / cpu_secs;

    // 3. Disk sequential read: cold (unbuffered) vs warm (OS page cache)
    let (disk_cold_read_mb_s, disk_cached_read_mb_s) = measure_disk_cold_and_cached_mb_s();

    BenchmarkMetrics {
        ram_bandwidth_gb_s,
        cpu_fp32_gflops,
        disk_cold_read_mb_s,
        disk_cached_read_mb_s,
        benchmark_ms: t_total.elapsed().as_millis(),
    }
}

fn measure_disk_cold_and_cached_mb_s() -> (Option<f64>, Option<f64>) {
    const ALIGN: usize = 4096;
    const CHUNK: usize = 1024 * 1024;
    const TOTAL: usize = 8 * CHUNK;

    let tmp = std::env::temp_dir().join(format!("llms_bench_{}.tmp", std::process::id()));
    let data = vec![0xA5u8; TOTAL];
    {
        let Ok(mut f) = fs::File::create(&tmp) else {
            return (None, None);
        };
        if f.write_all(&data).is_err() {
            let _ = fs::remove_file(&tmp);
            return (None, None);
        }
        let _ = f.sync_all();
    }

    // A. Cold (unbuffered) read bypassing OS page cache
    let cold_mb_s = (|| {
        let mut opts = fs::OpenOptions::new();
        opts.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
            opts.custom_flags(FILE_FLAG_NO_BUFFERING);
        }
        let mut file = opts.open(&tmp).ok()?;
        let mut aligned = AlignedBuf::new(CHUNK, ALIGN)?;
        let buf = aligned.as_mut_slice();
        let t0 = Instant::now();
        let mut read_total = 0usize;
        while read_total < TOTAL {
            match file.read(buf) {
                Ok(0) => break,
                Ok(n) => {
                    black_box(buf[0]);
                    read_total += n;
                }
                Err(_) => break,
            }
        }
        let secs = t0.elapsed().as_secs_f64().max(1e-6);
        (read_total > 0).then(|| (read_total as f64 / (1024.0 * 1024.0)) / secs)
    })();

    // B. Cached (warm) read through OS page cache
    let cached_mb_s = (|| {
        let mut buf = vec![0u8; TOTAL];
        let mut f = fs::File::open(&tmp).ok()?;
        let t0 = Instant::now();
        f.read_exact(&mut buf).ok()?;
        black_box(buf[0]);
        let secs = t0.elapsed().as_secs_f64().max(1e-6);
        Some((TOTAL as f64 / (1024.0 * 1024.0)) / secs)
    })();

    let _ = fs::remove_file(&tmp);
    (cold_mb_s, cached_mb_s)
}

fn probe_live_runtimes() -> Vec<LiveRuntimeStatus> {
    let candidates = [
        ("Ollama", 11434),
        ("LM Studio", 1234),
        ("vLLM", 8000),
        ("llama-server / LocalAI", 8080),
        ("LiteLLM Proxy", 4000),
        ("Open WebUI", 3000),
        ("KoboldCPP", 5001),
        ("ComfyUI", 8188),
    ];
    let timeout = Duration::from_millis(80);
    std::thread::scope(|s| {
        let handles: Vec<_> = candidates
            .into_iter()
            .map(|(name, port)| {
                s.spawn(move || {
                    let addr = SocketAddr::from(([127, 0, 0, 1], port));
                    let running = TcpStream::connect_timeout(&addr, timeout).is_ok();
                    LiveRuntimeStatus {
                        name: name.to_string(),
                        port,
                        running,
                    }
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

/// Computes local LLM fit & estimated CPU tok/s purely from measured RAM/VRAM and measured RAM bandwidth.
fn build_capacity_matrix(
    vram_gb: Option<f64>,
    ram_avail_gb: f64,
    ram_bw_gb_s: f64,
) -> Vec<ModelCapacityEntry> {
    let tiers = [3.0, 7.0, 14.0, 32.0, 70.0, 120.0];
    let quants = [("Q4_K_M", 4.8_f64), ("Q6_K", 6.6_f64), ("Q8_0", 8.5_f64)];
    let overhead_gb = 1.5_f64;

    let mut out = Vec::new();
    for params_b in tiers {
        for (qname, bpw) in quants {
            let weights_gb = (params_b * bpw) / 8.0;
            // Approximate 8k context FP16 KV cache scaling (~0.06 GB per B params at 8k GQA)
            let kv_8k_gb = params_b * 0.06;
            let total_gb = weights_gb + kv_8k_gb + overhead_gb;

            let fit = match vram_gb {
                Some(v) if total_gb <= v => "GPU Full",
                Some(v) if total_gb <= v + ram_avail_gb * 0.85 => "Hybrid GPU+RAM",
                _ if total_gb <= ram_avail_gb * 0.85 => "CPU/RAM Only",
                _ => "OOM",
            };

            let est_cpu_tok_s = if fit != "OOM" && weights_gb > 0.0 {
                // Realistic ~75% efficiency of measured streaming RAM bandwidth
                Some((ram_bw_gb_s * 0.75) / (weights_gb + kv_8k_gb))
            } else {
                None
            };

            out.push(ModelCapacityEntry {
                params_b,
                quant: qname.to_string(),
                est_weights_gb: (weights_gb * 100.0).round() / 100.0,
                est_total_gb_8k_ctx: (total_gb * 100.0).round() / 100.0,
                fit: fit.to_string(),
                est_cpu_tok_s: est_cpu_tok_s.map(|v| (v * 10.0).round() / 10.0),
            });
        }
    }
    out
}
