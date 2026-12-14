use std::time::{Duration, Instant};

/// 滑动窗口阶段耗时统计器（单位：微秒），用于输出 P50 / P95 / P99 延迟打点报告。
pub struct LatencyTracker {
    samples_us: Vec<u64>,
    capacity: usize,
    cursor: usize,
    filled: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LatencyPercentiles {
    pub count: usize,
    pub p50_ms: f32,
    pub p95_ms: f32,
    pub p99_ms: f32,
    pub max_ms: f32,
}

impl LatencyTracker {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(16);
        Self {
            samples_us: vec![0; cap],
            capacity: cap,
            cursor: 0,
            filled: false,
        }
    }

    pub fn record_duration(&mut self, d: Duration) {
        self.samples_us[self.cursor] = d.as_micros() as u64;
        self.cursor += 1;
        if self.cursor >= self.capacity {
            self.cursor = 0;
            self.filled = true;
        }
    }

    pub fn clear(&mut self) {
        self.cursor = 0;
        self.filled = false;
    }

    pub fn summary(&self) -> LatencyPercentiles {
        let len = if self.filled { self.capacity } else { self.cursor };
        if len == 0 {
            return LatencyPercentiles::default();
        }
        let mut sorted = self.samples_us[..len].to_vec();
        sorted.sort_unstable();

        let at = |pct: f64| -> f32 {
            let idx = ((len as f64 - 1.0) * pct).round() as usize;
            (sorted[idx.min(len - 1)] as f32) / 1000.0
        };

        LatencyPercentiles {
            count: len,
            p50_ms: at(0.50),
            p95_ms: at(0.95),
            p99_ms: at(0.99),
            max_ms: (sorted[len - 1] as f32) / 1000.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QualityDecision {
    pub bitrate_kbps: u32,
    pub target_fps: u8,
    pub max_width: u32,
    pub max_height: u32,
    pub changed: bool,
}

/// 基于 RTT、丢包率与单帧编码耗时的 AIMD 画质自适应控制器（含防抖冷却窗口）。
pub struct AdaptiveQualityController {
    min_bitrate_kbps: u32,
    max_bitrate_kbps: u32,
    current_bitrate_kbps: u32,
    max_fps: u8,
    current_fps: u8,
    base_max_w: u32,
    base_max_h: u32,
    current_max_w: u32,
    current_max_h: u32,
    last_adjust: Instant,
    min_hold_until: Instant,
    cooldown: Duration,
    /// 最近约 10 秒的 RTT 采样环，取最小值作为「链路无排队」的传播延迟基线。
    /// 用滑动窗口而不是全局最小值，是为了蜂窝网络切换基站、路由变路后基线能自动跟上。
    rtt_ring: [f32; RTT_RING_LEN],
    rtt_ring_filled: usize,
    rtt_ring_cursor: usize,
    baseline_rtt_ms: f32,
    queue_delay_ms: f32,
    /// 最近一个统计窗口内的队列峰值，用于抑制「降完就加」的振荡
    recent_queue_peak_ms: f32,
    queue_peak_window_start: Instant,
    /// 上次评估时刻，用于把码率恢复速率按真实时间归一化
    last_eval_at: Instant,
    /// 丢包率指数平滑值。应用层每秒只报一个样本，单次抖动（比如 30% 的偶发突发）
    /// 直接拿去砍码率会让画质每秒来回跳，进而反复重建编码器。
    loss_ema: f32,
    loss_ema_init: bool,
    /// 连续进入「深丢包」的采样次数，避免单点尖峰触发最狠的回退
    loss_panic_streak: u32,
    /// 连续触发「降帧条件」的采样次数，避免单次瞬时毛刺导致 60↔30 切帧重建 MF 编码器
    fps_panic_streak: u32,
    /// 上次改帧率的时刻。改帧率会重建 MF MFT 并强制吐一帧 IDR，必须施加迟滞冷却。
    last_fps_change: Instant,
    /// 上次改分辨率的时刻。改分辨率要重建编码器并强制 IDR，是延迟代价最大的动作，
    /// 必须严格限频，绝不能拿瞬时抖动去驱动它。
    last_res_change: Instant,
    lan_mode: bool,
}

/// 评估周期 500ms 时，24 个采样约等于 12 秒窗口。
const RTT_RING_LEN: usize = 24;

/// 排队延迟触发阈值（毫秒）。公网链路真正的「变卡」几乎都是自身发送速率超过瓶颈带宽后
/// 在路由器缓冲区里堆出来的排队延迟，而不是传播延迟本身。用排队延迟判拥塞，才能在
/// 跨网高基线 RTT（80~150ms）的链路上既不误判掉画质，又能及时收手不堆延迟。
const QUEUE_MILD_MS: f32 = 45.0;
const QUEUE_SEVERE_MS: f32 = 85.0;
/// 深队列阈值。播放视频这类高运动画面时，编码输出会从 1~2Mbps 直接顶到 10Mbps 以上，
/// 一旦超过家宽上行就会稳定压出 100ms+ 排队延迟，此时必须立刻回退而不是等冷却。
const QUEUE_PANIC_MS: f32 = 120.0;
const QUEUE_HEALTHY_MS: f32 = 18.0;
/// 抬升码率时要求最近窗口内没有出现过排队，避免「刚排完队又立刻加回去」的振荡。
const QUEUE_RAMP_GUARD_MS: f32 = 30.0;
/// 码率恢复速率（kbps/秒）。链路恢复后更快回到清晰档位，减少长时段糊画。
const HEALTHY_RAMP_KBPS_PER_SEC: f32 = 1800.0;
/// 队列峰值统计窗口
const QUEUE_PEAK_WINDOW: Duration = Duration::from_secs(6);
/// 两次分辨率切换的最小间隔。每次切换都会重建编码器 + 灌一个 IDR，
/// 在这次重建完成的瞬间，画面延迟会跳几十毫秒——所以宁可在同一档多待一会儿。
const RESOLUTION_HOLD: Duration = Duration::from_secs(25);
/// 两次帧率切换的最小间隔（MF 改帧率需重建 MFT 并吐 IDR），避免 5G/弱网下 60↔30 乒乓。
const FPS_HOLD: Duration = Duration::from_secs(8);

impl AdaptiveQualityController {
    pub fn new(
        initial_bitrate_kbps: u32,
        max_fps: u8,
        base_max_w: u32,
        base_max_h: u32,
    ) -> Self {
        let br = initial_bitrate_kbps.clamp(800, 50_000);
        let fps = max_fps.clamp(15, 240);
        Self {
            min_bitrate_kbps: 800,
            // 用户设定的码率就是上限。早前这里写成 `br.max(15_000)`，等于把 8Mbps 的设定
            // 悄悄放大到 15Mbps，链路一健康就一路爬到 15Mbps，放视频时直接把家宽上行顶满。
            max_bitrate_kbps: br,
            current_bitrate_kbps: br,
            max_fps: fps,
            current_fps: fps,
            base_max_w,
            base_max_h,
            current_max_w: base_max_w,
            current_max_h: base_max_h,
            last_adjust: Instant::now() - Duration::from_secs(10),
            min_hold_until: Instant::now(),
            cooldown: Duration::from_secs(3),
            rtt_ring: [0.0; RTT_RING_LEN],
            rtt_ring_filled: 0,
            rtt_ring_cursor: 0,
            baseline_rtt_ms: 0.0,
            queue_delay_ms: 0.0,
            recent_queue_peak_ms: 0.0,
            queue_peak_window_start: Instant::now() - QUEUE_PEAK_WINDOW,
            last_eval_at: Instant::now(),
            loss_ema: 0.0,
            loss_ema_init: false,
            loss_panic_streak: 0,
            fps_panic_streak: 0,
            last_fps_change: Instant::now() - FPS_HOLD,
            last_res_change: Instant::now() - RESOLUTION_HOLD,
            lan_mode: false,
        }
    }

    pub fn set_lan_mode(&mut self, lan_mode: bool) {
        self.lan_mode = lan_mode;
    }

    /// 分辨率只跟随「稳定码率档位」，不跟随瞬时网络抖动。
    /// 3Mbps 的链路上塞 1080p60 只会又糊又抖，按码率给一个合适的档位更划算；
    /// 局域网直连模式下死守原生分辨率，避免桌面文字因降分辨率变糊。
    fn tier_resolution(&self, bitrate_kbps: u32) -> (u32, u32) {
        if self.lan_mode && bitrate_kbps >= 3000 {
            return (self.base_max_w.max(640), self.base_max_h.max(360));
        }
        let (w, h) = if bitrate_kbps >= 4000 {
            (self.base_max_w, self.base_max_h)
        } else if bitrate_kbps >= 2500 {
            (self.base_max_w.min(1600), self.base_max_h.min(900))
        } else if bitrate_kbps >= 1400 {
            (self.base_max_w.min(1280), self.base_max_h.min(720))
        } else {
            (self.base_max_w.min(960), self.base_max_h.min(540))
        };
        (w.max(640), h.max(360))
    }

    /// Updates targets immediately when the user explicitly selects resolution/FPS/bitrate on client.
    pub fn set_manual_target(
        &mut self,
        bitrate_kbps: u32,
        target_fps: u8,
        max_w: u32,
        max_h: u32,
    ) {
        let br = bitrate_kbps.clamp(800, 50_000);
        let fps = target_fps.clamp(15, 240);
        self.max_bitrate_kbps = br.max(1_500);
        self.current_bitrate_kbps = br;
        self.max_fps = fps;
        self.current_fps = fps;
        self.base_max_w = max_w.max(640);
        self.base_max_h = max_h.max(360);
        self.current_max_w = self.base_max_w;
        self.current_max_h = self.base_max_h;
        let now = Instant::now();
        self.last_adjust = now;
        self.min_hold_until = now + Duration::from_secs(8);
        self.last_fps_change = now;
        self.fps_panic_streak = 0;
        self.last_res_change = now;
    }

    /// 记录一次 RTT 采样，用最近窗口的最小值当作传播延迟基线，返回当前排队延迟（毫秒）。
    fn update_queue_delay(&mut self, rtt_ms: u32) -> f32 {
        let rtt = rtt_ms.max(1) as f32;
        self.rtt_ring[self.rtt_ring_cursor] = rtt;
        self.rtt_ring_cursor = (self.rtt_ring_cursor + 1) % RTT_RING_LEN;
        if self.rtt_ring_filled < RTT_RING_LEN {
            self.rtt_ring_filled += 1;
        }
        let len = self.rtt_ring_filled.max(1);
        let min_rtt = self.rtt_ring[..len]
            .iter()
            .copied()
            .fold(f32::MAX, f32::min);
        self.baseline_rtt_ms = min_rtt;
        let queue = (rtt - min_rtt).max(0.0);
        self.queue_delay_ms = queue;
        queue
    }

    /// 当前估计的排队延迟（毫秒）：实测 RTT 减去窗口内最小 RTT。
    pub fn queue_delay_ms(&self) -> f32 {
        self.queue_delay_ms
    }

    /// 当前传播延迟基线（窗口内最小 RTT，毫秒）。
    pub fn baseline_rtt_ms(&self) -> f32 {
        self.baseline_rtt_ms
    }

    /// 根据网络观测指标计算目标码率、帧率与分辨率档位。
    pub fn evaluate(&mut self, rtt_ms: u32, loss_pct: f32, enc_p95_ms: f32) -> QualityDecision {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last_eval_at);
        self.last_eval_at = now;
        let queue_ms = self.update_queue_delay(rtt_ms);

        // 丢包率做非对称指数平滑：链路恶化时慢一点（避免单次 30% 尖峰就砍画质），
        // 链路恢复时快一点（否则会出现「已经好了还在连续砍码率」的塌陷）
        if self.loss_ema_init {
            self.loss_ema = if loss_pct < self.loss_ema {
                self.loss_ema * 0.4 + loss_pct * 0.6
            } else {
                self.loss_ema * 0.7 + loss_pct * 0.3
            };
        } else {
            self.loss_ema = loss_pct;
            self.loss_ema_init = true;
        }
        let loss = self.loss_ema;
        if loss >= 8.0 {
            self.loss_panic_streak = self.loss_panic_streak.saturating_add(1);
        } else {
            self.loss_panic_streak = 0;
        }
        if loss >= 12.0 || queue_ms >= QUEUE_PANIC_MS {
            self.fps_panic_streak = self.fps_panic_streak.saturating_add(1);
        } else {
            self.fps_panic_streak = 0;
        }

        // 队列峰值窗口：窗口内出现过的最大排队延迟，用来抑制「降完立刻又加回去」的振荡
        if now.saturating_duration_since(self.queue_peak_window_start) >= QUEUE_PEAK_WINDOW {
            self.queue_peak_window_start = now;
            self.recent_queue_peak_ms = queue_ms;
        } else {
            self.recent_queue_peak_ms = self.recent_queue_peak_ms.max(queue_ms);
        }

        let severe_congestion = loss >= 5.0 || queue_ms >= QUEUE_SEVERE_MS;
        // 排队延迟爆表说明瓶颈队列已经很深，必须立刻收发送速率，不能再等冷却窗口，
        // 否则对端要等几百毫秒才看到队列排空。丢包则要求连续两次确认，单点尖峰不算。
        let panic = queue_ms >= QUEUE_PANIC_MS || (loss >= 8.0 && self.loss_panic_streak >= 2);
        let min_cd = if severe_congestion {
            Duration::from_millis(800)
        } else {
            self.cooldown
        };
        if !panic
            && ((!severe_congestion && now < self.min_hold_until)
                || self.last_adjust.elapsed() < min_cd)
        {
            return QualityDecision {
                bitrate_kbps: self.current_bitrate_kbps,
                target_fps: self.current_fps,
                max_width: self.current_max_w,
                max_height: self.current_max_h,
                changed: false,
            };
        }

        let prev = (
            self.current_bitrate_kbps,
            self.current_fps,
            self.current_max_w,
            self.current_max_h,
        );

        let effective_min_br = if self.lan_mode {
            self.max_bitrate_kbps.min(6000).max(self.min_bitrate_kbps)
        } else {
            self.min_bitrate_kbps
        };

        let can_change_fps = now.saturating_duration_since(self.last_fps_change) >= FPS_HOLD;

        // 1. 严重网络拥塞：先狠降码率保流畅；仅持续深丢包/深队列且过帧率迟滞期才减帧，
        // 绝不在拥塞分支里反向把帧率抬高（避免 30↔60 乒乓反复重建 MF 编码器）。
        if loss >= 5.0 || queue_ms >= QUEUE_SEVERE_MS {
            let factor = if panic { 0.40 } else { 0.50 };
            self.current_bitrate_kbps = ((self.current_bitrate_kbps as f32) * factor)
                .round()
                .max(effective_min_br as f32) as u32;
            if can_change_fps {
                if (loss >= 12.0 || queue_ms >= QUEUE_PANIC_MS) && self.fps_panic_streak >= 2 {
                    self.current_fps = (self.current_fps / 2)
                        .max(30.min(self.max_fps))
                        .min(self.current_fps);
                } else if self.current_fps > 60 {
                    self.current_fps = (self.current_fps * 3 / 4)
                        .max(60.min(self.max_fps))
                        .min(self.current_fps);
                }
            }
        } else if enc_p95_ms > 70.0 {
            self.current_bitrate_kbps = ((self.current_bitrate_kbps as f32) * 0.70)
                .round()
                .max(effective_min_br.max(1500) as f32) as u32;
            if can_change_fps {
                self.current_fps = (self.current_fps / 2)
                    .max(30.min(self.max_fps))
                    .min(self.current_fps);
            }
        }
        // 2. 轻度排队/抖动或显卡编码偏忙：优先降码率、再降帧率（画质先糊一点），死保高帧率
        else if loss >= 1.5 || queue_ms >= QUEUE_MILD_MS {
            self.current_bitrate_kbps = ((self.current_bitrate_kbps as f32) * 0.70)
                .round()
                .max(effective_min_br.max(1500) as f32) as u32;
        } else if enc_p95_ms > 42.0 {
            self.current_bitrate_kbps = ((self.current_bitrate_kbps as f32) * 0.85)
                .round()
                .max(effective_min_br.max(2000) as f32) as u32;
            if can_change_fps {
                self.current_fps = (self.current_fps * 2 / 3)
                    .max(30.min(self.max_fps))
                    .min(self.current_fps);
            }
        }
        // 3. 网络通畅（队列已排空且近期没排过队）：按真实时间加性恢复码率，帧率过迟滞期再回升
        else if loss < 0.8
            && queue_ms < QUEUE_HEALTHY_MS
            && self.recent_queue_peak_ms < QUEUE_RAMP_GUARD_MS
            && enc_p95_ms < 35.0
        {
            let rate = if self.lan_mode { 3500.0 } else { HEALTHY_RAMP_KBPS_PER_SEC };
            let ramp = (rate * dt.as_secs_f32()).round() as u32;
            self.current_bitrate_kbps = (self.current_bitrate_kbps + ramp.max(50))
                .min(self.max_bitrate_kbps);
            if can_change_fps {
                self.current_fps = (self.current_fps + 30).min(self.max_fps);
            }
        }

        if self.current_fps != prev.1 {
            self.last_fps_change = now;
        }

        // 分辨率单独处理：只跟随稳定码率档位，且两次切换至少间隔 RESOLUTION_HOLD。
        // 早前是拥塞分支直接改分辨率，结果网络一抖就 720p→900p→1080p 来回跳，
        // 每次跳都要重建编码器 + 灌 IDR，那一瞬间就是几十毫秒的延迟尖峰。
        let (tier_w, tier_h) = self.tier_resolution(self.current_bitrate_kbps);
        if (tier_w, tier_h) != (self.current_max_w, self.current_max_h)
            && now.saturating_duration_since(self.last_res_change) >= RESOLUTION_HOLD
        {
            self.current_max_w = tier_w;
            self.current_max_h = tier_h;
            self.last_res_change = now;
        }

        // 只有「降码率」且幅度很小（<10% 且 <300kbps）时不值得下发：MF 改码率虽然走
        // SetValue 快路径，但客户端要重排缓冲、码控也要重新收敛，微调收益远小于抖动代价。
        let only_bitrate = self.current_fps == prev.1
            && self.current_max_w == prev.2
            && self.current_max_h == prev.3;
        let bitrate_delta = (self.current_bitrate_kbps as i64 - prev.0 as i64).unsigned_abs();
        let min_delta = ((prev.0 as f32 * 0.10).max(300.0)) as u64;
        if only_bitrate && self.current_bitrate_kbps < prev.0 && bitrate_delta < min_delta {
            self.current_bitrate_kbps = prev.0;
        }

        let changed = prev
            != (
                self.current_bitrate_kbps,
                self.current_fps,
                self.current_max_w,
                self.current_max_h,
            );
        if changed {
            self.last_adjust = Instant::now();
        }

        QualityDecision {
            bitrate_kbps: self.current_bitrate_kbps,
            target_fps: self.current_fps,
            max_width: self.current_max_w,
            max_height: self.current_max_h,
            changed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_tracker_computes_percentiles() {
        let mut t = LatencyTracker::new(100);
        for ms in 1..=100 {
            t.record_duration(Duration::from_millis(ms));
        }
        let s = t.summary();
        assert_eq!(s.count, 100);
        assert!((s.p50_ms - 50.0).abs() <= 1.5);
        assert!((s.p95_ms - 95.0).abs() <= 1.5);
        assert!((s.p99_ms - 99.0).abs() <= 1.5);
    }

    #[test]
    fn adaptive_controller_scales_down_and_recovers() {
        let mut ctrl = AdaptiveQualityController::new(8000, 60, 2560, 1440);
        // Severe packet loss -> immediate step down to 720p & lower bitrate
        let d1 = ctrl.evaluate(250, 6.0, 10.0);
        assert!(d1.changed);
        assert!(d1.bitrate_kbps < 6000);

        // Cooldown prevents immediate oscillation
        let d2 = ctrl.evaluate(15, 0.0, 5.0);
        assert!(!d2.changed);

        // 丢包平滑值回落需要几个样本；先止跌再回升，不能对同一个事件连续砍码率
        let mut prev_br = ctrl.evaluate(15, 0.0, 5.0).bitrate_kbps;
        let mut saw_increase = false;
        for _ in 0..12 {
            ctrl.min_hold_until = Instant::now() - Duration::from_secs(1);
            ctrl.last_adjust = Instant::now() - Duration::from_secs(5);
            let d = ctrl.evaluate(15, 0.0, 5.0);
            if d.bitrate_kbps > prev_br {
                saw_increase = true;
            }
            prev_br = d.bitrate_kbps;
        }
        assert!(saw_increase, "链路恢复后码率应当回升");
        assert!(prev_br >= 1500);

        // Manual target switch updates max_fps/current_fps and is not immediately reverted by 31ms spikes
        ctrl.set_manual_target(25_000, 120, 2560, 1440);
        let d_hold = ctrl.evaluate(5, 0.0, 31.5);
        assert!(!d_hold.changed);
        assert_eq!(d_hold.target_fps, 120);

        ctrl.min_hold_until = Instant::now() - Duration::from_secs(1);
        ctrl.last_adjust = Instant::now() - Duration::from_secs(5);
        let d_healthy = ctrl.evaluate(5, 0.0, 32.0);
        assert_eq!(d_healthy.target_fps, 120);
    }

    #[test]
    fn high_propagation_rtt_alone_does_not_throttle_but_queue_does() {
        let mut ctrl = AdaptiveQualityController::new(8000, 60, 2560, 1440);
        // 跨网链路基线 RTT 稳定在 130ms 且无排队：不应该因为「RTT 高」掉画质
        for _ in 0..6 {
            ctrl.min_hold_until = Instant::now() - Duration::from_secs(1);
            ctrl.last_adjust = Instant::now() - Duration::from_secs(5);
            let d = ctrl.evaluate(130, 0.0, 20.0);
            assert!(d.bitrate_kbps >= 8000, "高基线 RTT 不应触发降码率");
            assert!(d.max_width >= 1600, "高基线 RTT 不应触发降分辨率");
        }
        assert!(ctrl.queue_delay_ms() < QUEUE_HEALTHY_MS);

        // 同样是这条链路，排队延迟堆到 90ms（RTT 涨到 220ms）：必须立刻收码率
        ctrl.min_hold_until = Instant::now() - Duration::from_secs(1);
        ctrl.last_adjust = Instant::now() - Duration::from_secs(5);
        let d = ctrl.evaluate(220, 0.0, 20.0);
        assert!(d.changed);
        assert!(d.bitrate_kbps < 15000);
        assert!(ctrl.queue_delay_ms() >= QUEUE_SEVERE_MS - 5.0);
    }

    #[test]
    fn deep_queue_bypasses_cooldown_for_fast_attack() {
        let mut ctrl = AdaptiveQualityController::new(12000, 60, 1920, 1080);
        // 先给一段干净的 25ms 基线，再让 RTT 飙到 300ms
        ctrl.rtt_ring = [25.0; RTT_RING_LEN];
        ctrl.rtt_ring_filled = RTT_RING_LEN;
        // 刚刚调整过（冷却期内），但队列已积到 275ms，必须立刻降速
        ctrl.last_adjust = Instant::now();
        let d = ctrl.evaluate(300, 0.0, 10.0);
        assert!(d.changed, "深队列应绕过冷却窗口立即回退");
        assert!(d.bitrate_kbps < 12000);
    }

    #[test]
    fn resolution_tier_tracks_bitrate_not_transient_jitter() {
        let ctrl = AdaptiveQualityController::new(8000, 60, 1920, 1080);
        assert_eq!(ctrl.tier_resolution(8000), (1920, 1080));
        assert_eq!(ctrl.tier_resolution(3000), (1600, 900));
        assert_eq!(ctrl.tier_resolution(1800), (1280, 720));
        assert_eq!(ctrl.tier_resolution(900), (960, 540));
        // 客户端的 base 上限比档位小的时候不能反向放大
        let small = AdaptiveQualityController::new(8000, 60, 1280, 720);
        assert_eq!(small.tier_resolution(8000), (1280, 720));
        assert_eq!(small.tier_resolution(900), (960, 540));
    }

    #[test]
    fn bitrate_never_exceeds_user_setting() {
        // 回归：曾把上限写成 `br.max(15_000)`，用户设 8Mbps 也会一路爬到 15Mbps，
        // 播放视频时直接把家宽上行顶满，画面延迟被排队推到 200ms 以上。
        let mut ctrl = AdaptiveQualityController::new(8000, 60, 1920, 1080);
        for _ in 0..60 {
            ctrl.min_hold_until = Instant::now() - Duration::from_secs(1);
            ctrl.last_adjust = Instant::now() - Duration::from_secs(5);
            let d = ctrl.evaluate(40, 0.0, 10.0);
            assert!(
                d.bitrate_kbps <= 8000,
                "码率 {} 超过用户设定上限 8000",
                d.bitrate_kbps
            );
        }
    }

    #[test]
    fn converges_below_bottleneck_within_a_few_steps() {
        // 上行只够 4Mbps 却按 8Mbps 推流：深队列应立即回退，几步内收敛到瓶颈以下
        let mut ctrl = AdaptiveQualityController::new(8000, 60, 1920, 1080);
        ctrl.rtt_ring = [40.0; RTT_RING_LEN];
        ctrl.rtt_ring_filled = RTT_RING_LEN;
        let mut br = 8000;
        let mut steps = 0;
        while br > 4000 && steps < 10 {
            ctrl.min_hold_until = Instant::now() - Duration::from_secs(1);
            ctrl.last_adjust = Instant::now() - Duration::from_secs(5);
            let d = ctrl.evaluate(180, 0.0, 10.0); // 基线 40ms + 队列 140ms
            br = d.bitrate_kbps;
            steps += 1;
        }
        assert!(br <= 4000, "未收敛到瓶颈以下: {br}");
        assert!(steps <= 4, "回退步数过多: {steps}");
    }

    #[test]
    fn fps_does_not_oscillate_during_congestion() {
        let mut ctrl = AdaptiveQualityController::new(8000, 60, 1920, 1080);
        ctrl.rtt_ring = [30.0; RTT_RING_LEN];
        ctrl.rtt_ring_filled = RTT_RING_LEN;

        // 单次深队列尖峰：立刻降码率，但不急着切帧率（避免单点毛刺重建编码器）
        let d1 = ctrl.evaluate(220, 15.0, 5.0);
        assert!(d1.bitrate_kbps < 8000);
        assert_eq!(d1.target_fps, 60, "单次毛刺不应立刻降帧");

        // 连续第二次深队列：确认持续拥塞，降到 30fps
        let d2 = ctrl.evaluate(220, 15.0, 5.0);
        assert_eq!(d2.target_fps, 30, "持续拥塞应降到 30fps");

        // 随后仍处于重度丢包（6.5%）：绝不能把 30fps 反向抬回 60fps
        ctrl.last_adjust = Instant::now() - Duration::from_secs(5);
        ctrl.last_fps_change = Instant::now() - FPS_HOLD;
        let d3 = ctrl.evaluate(35, 6.5, 5.0);
        assert_eq!(d3.target_fps, 30, "拥塞期间不应把帧率抬回 60fps");

        // 刚恢复健康但在 FPS_HOLD 冷却期内：帧率暂不动
        ctrl.loss_ema = 0.0;
        ctrl.recent_queue_peak_ms = 0.0;
        ctrl.last_adjust = Instant::now() - Duration::from_secs(5);
        ctrl.last_fps_change = Instant::now();
        let d4 = ctrl.evaluate(30, 0.0, 5.0);
        assert_eq!(d4.target_fps, 30, "FPS_HOLD 内不应过早抬帧");

        // 超过 FPS_HOLD 且链路持续健康：升回 60fps
        ctrl.last_adjust = Instant::now() - Duration::from_secs(5);
        ctrl.last_fps_change = Instant::now() - FPS_HOLD;
        let d5 = ctrl.evaluate(30, 0.0, 5.0);
        assert_eq!(d5.target_fps, 60, "稳定健康且过迟滞期后应恢复 60fps");
    }
}
