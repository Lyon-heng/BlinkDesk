import React from 'react';
import {
  AbsoluteFill,
  Audio,
  interpolate,
  Sequence,
  spring,
  staticFile,
  useCurrentFrame,
  useVideoConfig,
} from 'remotion';
import { BrandMark, GlassCard } from './components/BrandMark';
import { CaptionCue, KineticCaptions } from './components/Captions';

export type PromoProps = {
  variant?: string;
};

// Scene timings @ 30fps matching trimmed edge-tts female voiceover clips (~102.5s = 1m42s)
const S1_START = 0;
const S1_DUR = 183; // 6.10s (s1 5.76s)
const S2_START = S1_START + S1_DUR; // 183
const S2_DUR = 300; // 10.00s (s2 9.69s)
const S3_START = S2_START + S2_DUR; // 483
const S3_DUR = 372; // 12.40s (s3 12.04s)
const S4_START = S3_START + S3_DUR; // 855
const S4_DUR = 465; // 15.50s (s4 15.09s)
const S5_START = S4_START + S4_DUR; // 1320
const S5_DUR = 459; // 15.30s (s5 14.90s)
const S6_START = S5_START + S5_DUR; // 1779
const S6_DUR = 483; // 16.10s (s6 15.75s)
const S7_START = S6_START + S6_DUR; // 2262
const S7_DUR = 426; // 14.20s (s7 13.84s)
const S8_START = S7_START + S7_DUR; // 2688
const S8_DUR = 387; // 12.90s (s8 12.29s)
export const TOTAL_PROMO_FRAMES = S8_START + S8_DUR; // 3075 frames = 102.5s @ 30fps

const CAPTION_CUES: CaptionCue[] = [
  // s1
  { startFrame: 0, endFrame: 66, text: '还在花钱买远控会员？' },
  { startFrame: 66, endFrame: 178, text: '手机控电脑，竟然能免费跑满 120 帧！' },
  // s2
  { startFrame: 183, endFrame: 325, text: '这就是全栈自研开源的 BlinkDesk，支持 Windows 与安卓双端' },
  { startFrame: 325, endFrame: 478, text: '全新冰晶高透悬浮界面，操作一目了然' },
  // s3
  { startFrame: 483, endFrame: 605, text: '第一大亮点：三向全能互控' },
  { startFrame: 605, endFrame: 730, text: '支持手机远程操控电脑、多台电脑桌面互控' },
  { startFrame: 730, endFrame: 850, text: '还能免 Root 直接无线投屏控安卓手机' },
  // s4
  { startFrame: 855, endFrame: 1005, text: '第二大亮点：真硬件级低延迟管道' },
  { startFrame: 1005, endFrame: 1175, text: 'DXGI 采集 + NVENC 编码，控制端默认 GPU 加速' },
  { startFrame: 1175, endFrame: 1315, text: '还能自由指定解码显卡，最高跑满 240Hz' },
  // s5
  { startFrame: 1320, endFrame: 1475, text: '第三大亮点：智能发现与多网络穿透' },
  { startFrame: 1475, endFrame: 1625, text: '局域网一键扫描直显设备名称，支持同网段免密直连' },
  { startFrame: 1625, endFrame: 1774, text: '跨网内置 P2P、Tailscale、WireGuard 与 TURN 兜底' },
  // s6
  { startFrame: 1779, endFrame: 1940, text: '第四大亮点：实用细节拉满' },
  { startFrame: 1940, endFrame: 2105, text: '自研虚拟显示器驱动，无屏也能挂载 2K/4K 高刷屏' },
  { startFrame: 2105, endFrame: 2256, text: '支持隐私防窥黑屏、多屏切换、热键隔离与剪贴板同步' },
  // s7
  { startFrame: 2262, endFrame: 2425, text: '安全方面毫不妥协：Ed25519 设备签名' },
  { startFrame: 2425, endFrame: 2565, text: 'Argon2id 零明文鉴权与本地密钥托管' },
  { startFrame: 2565, endFrame: 2682, text: '六位短码随时轮换，绝不上传明文密码' },
  // s8
  { startFrame: 2688, endFrame: 2865, text: '一款开源免费、无广告、不限速的跨端远控神器' },
  { startFrame: 2865, endFrame: 3068, text: 'Windows 与安卓安装包已备好，快去 GitHub 搜索 BlinkDesk 体验吧！' },
];

const AmbientBackdrop: React.FC<{ isVertical: boolean }> = ({ isVertical }) => {
  const frame = useCurrentFrame();
  const dx1 = Math.sin(frame / 24) * 44;
  const dy1 = Math.cos(frame / 28) * 36;
  const dx2 = Math.cos(frame / 26) * 48;
  const dy2 = Math.sin(frame / 22) * 34;

  return (
    <AbsoluteFill
      style={{
        background: 'linear-gradient(155deg, #EEF2F8 0%, #E7EEF8 52%, #EFF1F7 100%)',
        overflow: 'hidden',
      }}
    >
      <div
        style={{
          position: 'absolute',
          left: isVertical ? -120 + dx1 : -60 + dx1,
          top: isVertical ? 100 + dy1 : -80 + dy1,
          width: 860,
          height: 860,
          borderRadius: '50%',
          background: 'radial-gradient(circle, rgba(130, 198, 255, 0.56) 0%, rgba(130, 198, 255, 0) 68%)',
        }}
      />
      <div
        style={{
          position: 'absolute',
          right: -120 + dx2,
          top: isVertical ? 280 + dy2 : 30 + dy2,
          width: 780,
          height: 780,
          borderRadius: '50%',
          background: 'radial-gradient(circle, rgba(242, 172, 226, 0.44) 0%, rgba(242, 172, 226, 0) 68%)',
        }}
      />
      <div
        style={{
          position: 'absolute',
          left: '28%',
          bottom: -160 - dy1,
          width: 900,
          height: 740,
          borderRadius: '50%',
          background: 'radial-gradient(circle, rgba(255, 228, 152, 0.52) 0%, rgba(255, 228, 152, 0) 68%)',
        }}
      />
      <div
        style={{
          position: 'absolute',
          inset: 0,
          backgroundImage:
            'linear-gradient(rgba(50, 145, 255, 0.05) 1px, transparent 1px), linear-gradient(90deg, rgba(50, 145, 255, 0.05) 1px, transparent 1px)',
          backgroundSize: '56px 56px',
        }}
      />
    </AbsoluteFill>
  );
};

// ---------------- Scene 1: 1-Second Scroll-Stopping Hook (0..6.1s) ----------------
const Scene1Hook: React.FC<{ isVertical: boolean }> = ({ isVertical }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  // Instant pop at frame 0 (zero blank/black lead-in)
  const painSpring = spring({ frame, fps, config: { damping: 14, stiffness: 320, mass: 0.7 } });
  // Burst 120FPS at 0.6s (frame 18 @ 30fps)
  const switchProg = spring({
    frame: Math.max(0, frame - 18),
    fps,
    config: { damping: 13, stiffness: 230, mass: 0.8 },
  });

  const painScale = interpolate(painSpring, [0, 1], [1.18, 1]) * interpolate(switchProg, [0, 1], [1, 0.72]);
  const painOpacity = interpolate(switchProg, [0, 0.4], [1, 0], { extrapolateRight: 'clamp' });
  const painTranslateY = interpolate(switchProg, [0, 1], [0, isVertical ? -310 : -230]);

  const heroScale = interpolate(switchProg, [0, 1], [0.55, 1]);
  const heroOpacity = interpolate(switchProg, [0, 0.25], [0, 1], { extrapolateRight: 'clamp' });
  const ringRadius = interpolate(frame, [18, 52], [80, 620], { extrapolateLeft: 'clamp', extrapolateRight: 'clamp' });
  const ringOpacity = interpolate(frame, [18, 52], [0.58, 0], { extrapolateLeft: 'clamp', extrapolateRight: 'clamp' });

  const pillPop = spring({ frame: Math.max(0, frame - 55), fps, config: { damping: 15, stiffness: 200 } });

  return (
    <AbsoluteFill
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        padding: isVertical ? '200px 56px 350px' : '60px 100px 110px',
      }}
    >
      <div
        style={{
          position: 'absolute',
          width: ringRadius * 2,
          height: ringRadius * 2,
          borderRadius: '50%',
          border: '6px solid rgba(50, 145, 255, 0.65)',
          opacity: ringOpacity,
          pointerEvents: 'none',
        }}
      />

      {/* Paid Membership Pain Card (visible at frame 0!) */}
      <div
        style={{
          transform: `translateY(${painTranslateY}px) scale(${painScale})`,
          opacity: painOpacity,
          padding: isVertical ? '24px 38px' : '22px 42px',
          borderRadius: 28,
          background: 'rgba(255, 255, 255, 0.90)',
          border: '2.5px solid rgba(220, 38, 38, 0.40)',
          boxShadow: '0 24px 52px rgba(185, 28, 28, 0.14)',
          display: 'flex',
          alignItems: 'center',
          gap: 18,
        }}
      >
        <span
          style={{
            padding: '8px 18px',
            borderRadius: 999,
            background: '#FEE2E2',
            color: '#B91C1C',
            fontSize: isVertical ? 26 : 24,
            fontWeight: 900,
          }}
        >
          限速 30 帧 · 收费 ❌
        </span>
        <span
          style={{
            fontSize: isVertical ? 42 : 44,
            fontWeight: 900,
            color: '#1F2937',
            textDecoration: frame > 19 ? 'line-through' : 'none',
            textDecorationColor: '#DC2626',
            textDecorationThickness: '5px',
          }}
        >
          还在花钱买远控会员？
        </span>
      </div>

      {/* Explosive 120FPS 0-cost Reveal */}
      <div
        style={{
          position: 'absolute',
          transform: `scale(${heroScale})`,
          opacity: heroOpacity,
          display: 'flex',
          flexDirection: 'column',
          alignItems: 'center',
          textAlign: 'center',
          gap: isVertical ? 24 : 20,
        }}
      >
        <div
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: 16,
            padding: '12px 28px',
            borderRadius: 999,
            background: 'rgba(255, 255, 255, 0.85)',
            border: '2px solid rgba(50, 145, 255, 0.45)',
            boxShadow: '0 14px 32px rgba(40, 130, 255, 0.14)',
          }}
        >
          <BrandMark size={44} />
          <span style={{ fontSize: isVertical ? 32 : 30, fontWeight: 900, color: '#0F3A7A' }}>
            GitHub 开源免费 · 0 元白嫖
          </span>
        </div>

        <div
          style={{
            fontSize: isVertical ? 148 : 164,
            fontWeight: 900,
            lineHeight: 0.98,
            letterSpacing: -4,
            background: 'linear-gradient(125deg, #1055D4 0%, #247BFF 50%, #6A4BFF 100%)',
            WebkitBackgroundClip: 'text',
            WebkitTextFillColor: 'transparent',
            textShadow: 'none',
          }}
        >
          120 FPS
        </div>

        <div style={{ fontSize: isVertical ? 54 : 52, fontWeight: 900, color: '#0F2F66', letterSpacing: -1 }}>
          手机控电脑 · 免费跑满高刷
        </div>

        <div
          style={{
            marginTop: 8,
            transform: `translateY(${interpolate(pillPop, [0, 1], [36, 0])}px)`,
            opacity: pillPop,
            display: 'flex',
            gap: 18,
          }}
        >
          {['Windows PC 原生双端', 'Android 手机控制 / 投屏'].map((t) => (
            <div
              key={t}
              style={{
                padding: '14px 28px',
                borderRadius: 999,
                background: 'rgba(255, 255, 255, 0.80)',
                border: '1.5px solid #fff',
                boxShadow: '0 14px 30px rgba(15, 58, 122, 0.1)',
                fontSize: isVertical ? 26 : 25,
                fontWeight: 800,
                color: '#1C6EFF',
              }}
            >
              ● {t}
            </div>
          ))}
        </div>
      </div>
    </AbsoluteFill>
  );
};

// ---------------- Scene 2: Brand & Frosted Crystal UI Showcase ----------------
const Scene2Showcase: React.FC<{ isVertical: boolean }> = ({ isVertical }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const headerIn = spring({ frame, fps, config: { damping: 16, stiffness: 200 } });
  const pcIn = spring({ frame: Math.max(0, frame - 8), fps, config: { damping: 15, stiffness: 170 } });
  const phoneIn = spring({ frame: Math.max(0, frame - 16), fps, config: { damping: 15, stiffness: 170 } });
  const sheenX = interpolate(frame % 90, [0, 90], [-400, 1200]);

  return (
    <AbsoluteFill
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        padding: isVertical ? '195px 52px 345px' : '54px 96px 115px',
        justifyContent: 'space-between',
      }}
    >
      <div
        style={{
          opacity: headerIn,
          transform: `translateY(${interpolate(headerIn, [0, 1], [24, 0])}px)`,
          textAlign: 'center',
        }}
      >
        <div
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: 12,
            padding: '10px 24px',
            borderRadius: 999,
            background: 'rgba(255,255,255,0.84)',
            border: '1.5px solid #fff',
            fontSize: isVertical ? 26 : 24,
            fontWeight: 800,
            color: '#1C6EFF',
            marginBottom: 14,
          }}
        >
          <BrandMark size={34} /> Rust + Go + Kotlin 全栈自研开源
        </div>
        <div style={{ fontSize: isVertical ? 64 : 58, fontWeight: 900, color: '#0F2F66', letterSpacing: -1.5 }}>
          全新冰晶高透界面 · 双端一目了然
        </div>
      </div>

      <div
        style={{
          position: 'relative',
          width: '100%',
          maxWidth: isVertical ? 980 : 1480,
          flex: 1,
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
        }}
      >
        {/* Windows Console Card */}
        <GlassCard
          style={{
            width: isVertical ? 820 : 940,
            height: isVertical ? 495 : 580,
            marginRight: isVertical ? 90 : 280,
            marginBottom: isVertical ? 235 : 30,
            padding: 22,
            transform: `translateX(${interpolate(pcIn, [0, 1], [-120, 0])}px) rotate(-1.2deg)`,
            opacity: pcIn,
            overflow: 'hidden',
            position: 'relative',
            display: 'flex',
            flexDirection: 'column',
            gap: 14,
          }}
        >
          <div
            style={{
              position: 'absolute',
              top: -120,
              left: sheenX,
              width: 190,
              height: 900,
              background: 'linear-gradient(90deg, transparent, rgba(255,255,255,0.45), transparent)',
              transform: 'rotate(24deg)',
              pointerEvents: 'none',
            }}
          />
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
              <BrandMark size={28} />
              <span style={{ fontSize: 19, fontWeight: 800, color: '#14171F' }}>BlinkDesk · Windows 控制台</span>
            </div>
            <span
              style={{
                padding: '5px 14px',
                borderRadius: 999,
                background: '#DCF5E7',
                color: '#0E8A4A',
                fontSize: 14,
                fontWeight: 800,
              }}
            >
              ● 120FPS LIVE
            </span>
          </div>
          <div style={{ flex: 1, display: 'flex', gap: 16 }}>
            <div
              style={{
                width: 210,
                borderRadius: 20,
                background: 'rgba(244,248,255,0.88)',
                border: '1px solid #DCE5F2',
                padding: 15,
                display: 'flex',
                flexDirection: 'column',
                gap: 10,
              }}
            >
              <div style={{ fontSize: 13, fontWeight: 800, color: '#7A8599' }}>我的设备 (2)</div>
              <div
                style={{
                  padding: '10px 12px',
                  borderRadius: 12,
                  background: 'rgba(50,145,255,0.16)',
                  border: '1px solid rgba(50,145,255,0.45)',
                  color: '#0F3A7A',
                  fontWeight: 800,
                  fontSize: 15,
                }}
              >
                ● 主力台式机
              </div>
              <div
                style={{
                  padding: '10px 12px',
                  borderRadius: 12,
                  background: 'rgba(255,255,255,0.84)',
                  color: '#4B5568',
                  fontWeight: 700,
                  fontSize: 15,
                }}
              >
                ○ 安卓无线投屏
              </div>
              <div style={{ marginTop: 'auto', fontSize: 13, fontWeight: 800, color: '#7A8599' }}>工作区</div>
              <div style={{ fontSize: 14, fontWeight: 700, color: '#1C6EFF' }}>本机被控 · 就绪</div>
              <div style={{ fontSize: 14, fontWeight: 700, color: '#0E8A4A' }}>虚拟显示器 · VDD</div>
            </div>
            <div style={{ flex: 1, display: 'flex', flexDirection: 'column', gap: 14 }}>
              <div
                style={{
                  flex: 1.3,
                  borderRadius: 22,
                  background: 'linear-gradient(135deg, #2882FF 0%, #4E86FF 50%, #7864FF 100%)',
                  padding: 26,
                  color: '#fff',
                  display: 'flex',
                  flexDirection: 'column',
                  justifyContent: 'space-between',
                }}
              >
                <div
                  style={{
                    width: 'fit-content',
                    padding: '6px 14px',
                    borderRadius: 999,
                    background: 'rgba(255,255,255,0.22)',
                    fontSize: 14,
                    fontWeight: 700,
                  }}
                >
                  ● 免密直连 · 9 ms
                </div>
                <div>
                  <div style={{ fontSize: 34, fontWeight: 900 }}>Workstation Pro</div>
                  <div style={{ fontSize: 17, opacity: 0.9 }}>H.265 硬解 · 局域网零延迟直通</div>
                </div>
                <div
                  style={{
                    width: 'fit-content',
                    padding: '11px 26px',
                    borderRadius: 999,
                    background: 'rgba(255,255,255,0.94)',
                    color: '#0F3A7A',
                    fontWeight: 800,
                    fontSize: 16,
                  }}
                >
                  发起远程控制 →
                </div>
              </div>
              <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12 }}>
                <div style={{ borderRadius: 18, background: '#F6F9FE', border: '1px solid #DCE5F2', padding: 15 }}>
                  <div style={{ fontSize: 12, fontWeight: 700, color: '#7A8599' }}>DECODE GPU</div>
                  <div style={{ fontSize: 23, fontWeight: 900, color: '#1C6EFF' }}>GPU 0 硬解</div>
                </div>
                <div style={{ borderRadius: 18, background: '#F6F9FE', border: '1px solid #DCE5F2', padding: 15 }}>
                  <div style={{ fontSize: 12, fontWeight: 700, color: '#7A8599' }}>TARGET FPS</div>
                  <div style={{ fontSize: 23, fontWeight: 900, color: '#0E8A4A' }}>240 Hz 就绪</div>
                </div>
              </div>
            </div>
          </div>
        </GlassCard>

        {/* Android App Mockup */}
        <div
          style={{
            position: 'absolute',
            right: isVertical ? 26 : 80,
            bottom: isVertical ? 20 : 12,
            width: isVertical ? 320 : 340,
            height: isVertical ? 610 : 635,
            borderRadius: 46,
            background: 'linear-gradient(145deg, #FFFFFF 0%, #DCE6F7 100%)',
            padding: 12,
            boxShadow: '0 36px 76px rgba(15, 47, 102, 0.28), 0 0 0 2px rgba(255,255,255,0.94)',
            transform: `translateY(${interpolate(phoneIn, [0, 1], [120, 0])}px) rotate(3deg)`,
            opacity: phoneIn,
          }}
        >
          <div
            style={{
              width: '100%',
              height: '100%',
              borderRadius: 35,
              background:
                'radial-gradient(circle at 20% 20%, rgba(149,201,255,0.55), transparent 55%), #EDF0F5',
              padding: '18px 16px',
              display: 'flex',
              flexDirection: 'column',
              gap: 12,
            }}
          >
            <div style={{ width: 92, height: 20, borderRadius: 999, background: '#14171F', margin: '0 auto' }} />
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
              <span style={{ fontSize: 20, fontWeight: 900, color: '#14171F' }}>BlinkDesk</span>
              <span
                style={{
                  padding: '4px 10px',
                  borderRadius: 999,
                  background: '#DCF5E7',
                  color: '#0E8A4A',
                  fontSize: 12,
                  fontWeight: 800,
                }}
              >
                ● 免密可连
              </span>
            </div>
            <div
              style={{
                borderRadius: 20,
                background: 'linear-gradient(135deg, #2882FF 0%, #7864FF 100%)',
                padding: 16,
                color: '#fff',
              }}
            >
              <div style={{ fontSize: 12, fontWeight: 700, opacity: 0.9 }}>● LIVE · 120FPS</div>
              <div style={{ fontSize: 22, fontWeight: 900, marginTop: 4 }}>主力台式机</div>
              <div
                style={{
                  marginTop: 12,
                  borderRadius: 999,
                  background: 'rgba(255,255,255,0.92)',
                  color: '#0F3A7A',
                  fontSize: 14,
                  fontWeight: 800,
                  textAlign: 'center',
                  padding: '9px 0',
                }}
              >
                发起远程控制 →
              </div>
            </div>
            {['TARGET FPS · 120 Hz', '局域网电脑 · 免密', '手机无线投屏 · 极速'].map((row) => (
              <div
                key={row}
                style={{
                  borderRadius: 16,
                  background: 'rgba(255,255,255,0.85)',
                  border: '1px solid #fff',
                  padding: '13px 14px',
                  fontSize: 14,
                  fontWeight: 800,
                  color: '#14171F',
                }}
              >
                {row}
              </div>
            ))}
          </div>
        </div>
      </div>
    </AbsoluteFill>
  );
};

// ---------------- Scene 3: Feature 1 — Three-Way Control ----------------
const Scene3ThreeWay: React.FC<{ isVertical: boolean }> = ({ isVertical }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const cards = [
    {
      tag: 'PHONE → PC',
      title: '手机远程控电脑',
      bullets: ['指尖触控 + 悬浮虚拟键鼠/手柄', '120FPS 流畅串流、远程办公打游戏'],
      accent: '#1C6EFF',
      bg: '#DCEEFF',
      start: 0,
    },
    {
      tag: 'PC → PC',
      title: '多台电脑桌面互控',
      bullets: ['独立低延迟窗口、支持 GPU 指定硬解', '全屏自动隔离 Win / Alt+Tab 本机热键'],
      accent: '#6A4BFF',
      bg: '#EEEBFF',
      start: 105,
    },
    {
      tag: 'PC → PHONE',
      title: '电脑无线投屏控手机',
      bullets: ['免 Root 无线调试直连、MediaCodec 硬编', '电脑鼠标直接滑动点击 + 声音同步回传'],
      accent: '#0E8A4A',
      bg: '#DCF5E7',
      start: 215,
    },
  ];

  const activeIdx = frame < 110 ? 0 : frame < 225 ? 1 : 2;

  return (
    <AbsoluteFill
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        padding: isVertical ? '200px 54px 345px' : '56px 100px 115px',
        gap: isVertical ? 26 : 30,
      }}
    >
      <div style={{ textAlign: 'center' }}>
        <div style={{ fontSize: isVertical ? 28 : 24, fontWeight: 800, color: '#1C6EFF', marginBottom: 8 }}>
          FEATURE 01 · 三向全能互控
        </div>
        <div style={{ fontSize: isVertical ? 64 : 58, fontWeight: 900, color: '#0F2F66', letterSpacing: -1.5 }}>
          电脑与手机，想怎么控就怎么控
        </div>
      </div>

      <div
        style={{
          width: '100%',
          maxWidth: isVertical ? 970 : 1680,
          display: 'grid',
          gridTemplateColumns: isVertical ? '1fr' : 'repeat(3, 1fr)',
          gap: isVertical ? 22 : 26,
        }}
      >
        {cards.map((c, idx) => {
          const pop = spring({
            frame: Math.max(0, frame - idx * 14),
            fps,
            config: { damping: 15, stiffness: 200 },
          });
          const focused = idx === activeIdx;
          return (
            <GlassCard
              key={c.title}
              style={{
                padding: isVertical ? '28px 32px' : '34px 30px',
                transform: `translateY(${interpolate(pop, [0, 1], [40, 0])}px) scale(${focused ? 1.02 : 0.99})`,
                opacity: pop,
                border: focused ? `2.5px solid ${c.accent}` : '2px solid rgba(255,255,255,0.96)',
                boxShadow: focused
                  ? `0 26px 56px ${c.accent}26`
                  : '0 20px 44px rgba(20, 52, 110, 0.10)',
              }}
            >
              <span
                style={{
                  display: 'inline-block',
                  padding: '6px 16px',
                  borderRadius: 999,
                  background: c.bg,
                  color: c.accent,
                  fontSize: 18,
                  fontWeight: 900,
                }}
              >
                {c.tag}
              </span>
              <div style={{ fontSize: isVertical ? 36 : 34, fontWeight: 900, color: '#0F3A7A', marginTop: 14 }}>
                {c.title}
              </div>
              <div style={{ display: 'flex', flexDirection: 'column', gap: 10, marginTop: 14 }}>
                {c.bullets.map((b) => (
                  <div
                    key={b}
                    style={{
                      fontSize: isVertical ? 24 : 22,
                      fontWeight: 600,
                      color: '#3D4C66',
                      lineHeight: 1.45,
                    }}
                  >
                    ● {b}
                  </div>
                ))}
              </div>
            </GlassCard>
          );
        })}
      </div>
    </AbsoluteFill>
  );
};

// ---------------- Scene 4: Feature 2 — GPU Hardware Pipeline & 240Hz ----------------
const Scene4GpuPipeline: React.FC<{ isVertical: boolean }> = ({ isVertical }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const card1 = spring({ frame, fps, config: { damping: 15, stiffness: 200 } });
  const card2 = spring({ frame: Math.max(0, frame - 16), fps, config: { damping: 15, stiffness: 200 } });

  const selectedGpu = frame < 140 ? 0 : frame < 280 ? 1 : 2;
  const gpus = [
    { name: '自动优先 GPU 0', detail: '智能识别最高性能显卡' },
    { name: 'GPU 0 · 独立显卡 (D3D11VA)', detail: '零拷贝显存直通渲染 · 零 CPU 占用' },
    { name: 'NVIDIA NVENC / H.265', detail: '硬件编码高压缩比，画质锐利不糊' },
  ];

  const fpsVal = Math.round(
    interpolate(frame, [40, 260], [60, 240], { extrapolateLeft: 'clamp', extrapolateRight: 'clamp' })
  );

  return (
    <AbsoluteFill
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        padding: isVertical ? '200px 54px 345px' : '56px 100px 115px',
        gap: isVertical ? 28 : 30,
      }}
    >
      <div style={{ textAlign: 'center' }}>
        <div style={{ fontSize: isVertical ? 28 : 24, fontWeight: 800, color: '#1C6EFF', marginBottom: 8 }}>
          FEATURE 02 · 真硬件级管道
        </div>
        <div style={{ fontSize: isVertical ? 64 : 58, fontWeight: 900, color: '#0F2F66', letterSpacing: -1.5 }}>
          指定显卡硬解 · 最高 240Hz 高刷
        </div>
      </div>

      <div
        style={{
          width: '100%',
          maxWidth: isVertical ? 970 : 1640,
          display: 'grid',
          gridTemplateColumns: isVertical ? '1fr' : '1.15fr 0.85fr',
          gap: 26,
        }}
      >
        {/* Left: GPU Selector Interactive Animation */}
        <GlassCard style={{ padding: isVertical ? 32 : 34, opacity: card1, transform: `scale(${interpolate(card1, [0, 1], [0.94, 1])})` }}>
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 18 }}>
            <span style={{ fontSize: 22, fontWeight: 800, color: '#64748B' }}>控制端解码 GPU 选择</span>
            <span
              style={{
                padding: '6px 16px',
                borderRadius: 999,
                background: '#DCF5E7',
                color: '#0E8A4A',
                fontSize: 18,
                fontWeight: 900,
              }}
            >
              GPU 硬件加速默认开启
            </span>
          </div>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            {gpus.map((g, i) => {
              const active = i === selectedGpu;
              return (
                <div
                  key={g.name}
                  style={{
                    padding: '18px 22px',
                    borderRadius: 20,
                    background: active
                      ? 'linear-gradient(135deg, rgba(50,145,255,0.18), rgba(120,100,255,0.14))'
                      : 'rgba(244,248,255,0.85)',
                    border: active ? '2px solid #3291FF' : '1.5px solid #DCE5F2',
                  }}
                >
                  <div style={{ fontSize: 26, fontWeight: 900, color: active ? '#0F3A7A' : '#4B5568' }}>
                    {active ? '✓ ' : '○ '}
                    {g.name}
                  </div>
                  <div style={{ fontSize: 19, fontWeight: 600, color: '#5A6782', marginTop: 4 }}>{g.detail}</div>
                </div>
              );
            })}
          </div>
        </GlassCard>

        {/* Right: FPS & Latency Meter */}
        <GlassCard
          style={{
            padding: isVertical ? 32 : 36,
            opacity: card2,
            transform: `scale(${interpolate(card2, [0, 1], [0.94, 1])})`,
            display: 'flex',
            flexDirection: 'column',
            justifyContent: 'space-between',
            gap: 18,
          }}
        >
          <div>
            <div style={{ fontSize: 22, fontWeight: 800, color: '#64748B' }}>DXGI 桌面采集 + 实时高帧率</div>
            <div
              style={{
                fontSize: isVertical ? 96 : 108,
                fontWeight: 900,
                lineHeight: 1.05,
                marginTop: 12,
                background: 'linear-gradient(120deg, #1055D4 0%, #6A4BFF 100%)',
                WebkitBackgroundClip: 'text',
                WebkitTextFillColor: 'transparent',
                textShadow: 'none',
              }}
            >
              {fpsVal} Hz
            </div>
          </div>

          <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 14 }}>
            <div style={{ padding: '18px 20px', borderRadius: 20, background: '#F6F9FE', border: '1px solid #DCE5F2' }}>
              <div style={{ fontSize: 16, fontWeight: 700, color: '#7A8599' }}>端到端延迟</div>
              <div style={{ fontSize: 36, fontWeight: 900, color: '#0E8A4A', marginTop: 4 }}>2–9 ms</div>
            </div>
            <div style={{ padding: '18px 20px', borderRadius: 20, background: '#F6F9FE', border: '1px solid #DCE5F2' }}>
              <div style={{ fontSize: 16, fontWeight: 700, color: '#7A8599' }}>编码格式</div>
              <div style={{ fontSize: 36, fontWeight: 900, color: '#1C6EFF', marginTop: 4 }}>H.265</div>
            </div>
          </div>
        </GlassCard>
      </div>
    </AbsoluteFill>
  );
};

// ---------------- Scene 5: Feature 3 — Smart Discovery & Multi-Network Penetration ----------------
const Scene5Networking: React.FC<{ isVertical: boolean }> = ({ isVertical }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const devices = [
    { name: 'Workstation-PC', meta: '同网段 · 一键直连', tag: '免密', color: '#0E8A4A', bg: '#DCF5E7', delay: 20 },
    { name: 'Studio-Render', meta: 'Windows 被控端 · 240Hz', tag: 'LAN', color: '#1C6EFF', bg: '#DCEEFF', delay: 45 },
    { name: 'Xiaomi 13 (Android)', meta: '无线调试 · 真触摸', tag: '极速', color: '#6A4BFF', bg: '#EEEBFF', delay: 70 },
  ];

  const routes = [
    { title: '局域网直连', desc: 'UDP 广播秒发现设备名' },
    { title: 'WebRTC P2P 打洞', desc: '双栈 IPv4 / IPv6 直通' },
    { title: 'Tailscale / WireGuard', desc: '内嵌异地加密组网' },
    { title: 'TURN 中继兜底', desc: '复杂 NAT 也能稳连' },
  ];

  const activeRoute = Math.floor((frame / 90) % 4);

  return (
    <AbsoluteFill
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        padding: isVertical ? '200px 54px 345px' : '56px 100px 115px',
        gap: isVertical ? 26 : 30,
      }}
    >
      <div style={{ textAlign: 'center' }}>
        <div style={{ fontSize: isVertical ? 28 : 24, fontWeight: 800, color: '#1C6EFF', marginBottom: 8 }}>
          FEATURE 03 · 智能发现与多网穿透
        </div>
        <div style={{ fontSize: isVertical ? 56 : 58, fontWeight: 900, color: '#0F2F66', letterSpacing: -1.5 }}>
          直显设备名 · 同网免密 · 跨网穿透
        </div>
      </div>

      <div
        style={{
          width: '100%',
          maxWidth: isVertical ? 970 : 1640,
          display: 'grid',
          gridTemplateColumns: isVertical ? '1fr' : '1fr 1fr',
          gap: 24,
        }}
      >
        <GlassCard style={{ padding: isVertical ? 28 : 32 }}>
          <div style={{ fontSize: 22, fontWeight: 800, color: '#64748B', marginBottom: 16 }}>
            我的设备 · 扫描直显真实设备名
          </div>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            {devices.map((d) => {
              const sp = spring({ frame: Math.max(0, frame - d.delay), fps, config: { damping: 15, stiffness: 200 } });
              return (
                <div
                  key={d.name}
                  style={{
                    transform: `translateX(${interpolate(sp, [0, 1], [-40, 0])}px)`,
                    opacity: sp,
                    padding: '16px 20px',
                    borderRadius: 18,
                    background: 'rgba(255,255,255,0.88)',
                    border: '1.5px solid #DCE5F2',
                    display: 'flex',
                    justifyContent: 'space-between',
                    alignItems: 'center',
                  }}
                >
                  <div>
                    <div style={{ fontSize: 26, fontWeight: 900, color: '#0F3A7A' }}>{d.name}</div>
                    <div style={{ fontSize: 18, fontWeight: 600, color: '#64748B', marginTop: 2 }}>{d.meta}</div>
                  </div>
                  <span
                    style={{
                      padding: '6px 16px',
                      borderRadius: 999,
                      background: d.bg,
                      color: d.color,
                      fontSize: 18,
                      fontWeight: 900,
                    }}
                  >
                    {d.tag}
                  </span>
                </div>
              );
            })}
          </div>
        </GlassCard>

        <GlassCard style={{ padding: isVertical ? 28 : 32 }}>
          <div style={{ fontSize: 22, fontWeight: 800, color: '#64748B', marginBottom: 16 }}>
            四重网络自适应链路（自动平滑回退）
          </div>
          <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 14 }}>
            {routes.map((r, i) => {
              const on = i === activeRoute;
              return (
                <div
                  key={r.title}
                  style={{
                    padding: '20px 18px',
                    borderRadius: 20,
                    background: on ? 'linear-gradient(135deg, #2882FF 0%, #6A4BFF 100%)' : 'rgba(244,248,255,0.88)',
                    color: on ? '#fff' : '#0F3A7A',
                    border: on ? 'none' : '1.5px solid #DCE5F2',
                  }}
                >
                  <div style={{ fontSize: 24, fontWeight: 900 }}>{r.title}</div>
                  <div style={{ fontSize: 18, fontWeight: 600, opacity: on ? 0.92 : 0.72, marginTop: 6 }}>{r.desc}</div>
                </div>
              );
            })}
          </div>
        </GlassCard>
      </div>
    </AbsoluteFill>
  );
};

// ---------------- Scene 6: Feature 4 — Self-Developed VDD + Practical Details ----------------
const Scene6Details: React.FC<{ isVertical: boolean }> = ({ isVertical }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const resOptions = ['1920×1080', '2560×1440', '3840×2160 4K'];
  const activeRes = Math.floor((frame / 110) % 3);

  const items = [
    { badge: 'PRIVACY', title: '隐私黑屏防窥', desc: '远控时一键熄灭/遮蔽物理主屏，旁人看不见' },
    { badge: 'MULTI', title: '多显示器秒切', desc: '工具栏一键切换扩展屏，支持副屏独立控制' },
    { badge: 'HOTKEY', title: '全屏热键隔离', desc: '全屏状态下 Win / Alt+Tab 直达远端电脑' },
    { badge: 'SYNC', title: '剪贴板双向同步', desc: '手机与电脑复制文字自动互通，哈希防回环' },
  ];

  return (
    <AbsoluteFill
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        padding: isVertical ? '200px 54px 345px' : '56px 100px 115px',
        gap: isVertical ? 24 : 26,
      }}
    >
      <div style={{ textAlign: 'center' }}>
        <div style={{ fontSize: isVertical ? 28 : 24, fontWeight: 800, color: '#1C6EFF', marginBottom: 8 }}>
          FEATURE 04 · 实用细节拉满
        </div>
        <div style={{ fontSize: isVertical ? 64 : 58, fontWeight: 900, color: '#0F2F66', letterSpacing: -1.5 }}>
          自研虚拟屏 + 远程办公高效神器
        </div>
      </div>

      {/* Top VDD Hero Card */}
      <GlassCard
        style={{
          width: '100%',
          maxWidth: isVertical ? 970 : 1640,
          padding: isVertical ? '26px 30px' : '26px 34px',
          display: 'flex',
          flexDirection: isVertical ? 'column' : 'row',
          justifyContent: 'space-between',
          alignItems: isVertical ? 'flex-start' : 'center',
          gap: 18,
        }}
      >
        <div>
          <span
            style={{
              padding: '6px 16px',
              borderRadius: 999,
              background: '#DCF5E7',
              color: '#0E8A4A',
              fontSize: 18,
              fontWeight: 900,
            }}
          >
            IddCx 自研虚拟显示器 · 已挂载
          </span>
          <div style={{ fontSize: isVertical ? 36 : 34, fontWeight: 900, color: '#0F3A7A', marginTop: 10 }}>
            无头主机不插屏幕也能 2K / 4K 流畅远程
          </div>
        </div>
        <div style={{ display: 'flex', gap: 12, flexWrap: 'wrap' }}>
          {resOptions.map((r, i) => (
            <div
              key={r}
              style={{
                padding: '12px 22px',
                borderRadius: 999,
                background: i === activeRes ? '#1C6EFF' : 'rgba(244,248,255,0.9)',
                color: i === activeRes ? '#fff' : '#0F3A7A',
                border: '1.5px solid #DCE5F2',
                fontSize: 22,
                fontWeight: 800,
              }}
            >
              {r}
            </div>
          ))}
        </div>
      </GlassCard>

      {/* 4 Detail Tiles */}
      <div
        style={{
          width: '100%',
          maxWidth: isVertical ? 970 : 1640,
          display: 'grid',
          gridTemplateColumns: isVertical ? '1fr 1fr' : 'repeat(4, 1fr)',
          gap: 18,
        }}
      >
        {items.map((it, idx) => {
          const sp = spring({ frame: Math.max(0, frame - idx * 18), fps, config: { damping: 15, stiffness: 200 } });
          return (
            <GlassCard
              key={it.title}
              style={{
                padding: isVertical ? '22px 22px' : '26px 24px',
                transform: `translateY(${interpolate(sp, [0, 1], [32, 0])}px)`,
                opacity: sp,
              }}
            >
              <span
                style={{
                  display: 'inline-block',
                  padding: '4px 12px',
                  borderRadius: 999,
                  background: '#DCEEFF',
                  color: '#1C6EFF',
                  fontSize: 15,
                  fontWeight: 900,
                }}
              >
                {it.badge}
              </span>
              <div style={{ fontSize: isVertical ? 28 : 28, fontWeight: 900, color: '#0F3A7A', marginTop: 12 }}>
                {it.title}
              </div>
              <div style={{ fontSize: isVertical ? 20 : 20, fontWeight: 600, color: '#4B5568', marginTop: 8, lineHeight: 1.45 }}>
                {it.desc}
              </div>
            </GlassCard>
          );
        })}
      </div>
    </AbsoluteFill>
  );
};

// ---------------- Scene 7: Feature 5 — Zero-Knowledge Security ----------------
const Scene7Security: React.FC<{ isVertical: boolean }> = ({ isVertical }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const shields = [
    { k: 'Ed25519 设备指纹签名', v: '每台设备独立非对称身份，防止伪造劫持' },
    { k: 'Argon2id 零明文鉴权', v: '挑战应答式密码验证，服务器不接触明文密码' },
    { k: '系统硬件级密钥托管', v: 'Windows DPAPI 与 AndroidKeyStore AES-GCM 本地加密' },
    { k: '6 位短码随时轮换 + SAS 核验', v: '连接口令一键刷新，会话实时核对 6 位安全指纹' },
  ];

  return (
    <AbsoluteFill
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        padding: isVertical ? '200px 54px 345px' : '56px 100px 115px',
        gap: isVertical ? 26 : 30,
      }}
    >
      <div style={{ textAlign: 'center' }}>
        <div style={{ fontSize: isVertical ? 28 : 24, fontWeight: 800, color: '#6A4BFF', marginBottom: 8 }}>
          SECURITY · 零明文安全架构
        </div>
        <div style={{ fontSize: isVertical ? 64 : 58, fontWeight: 900, color: '#0F2F66', letterSpacing: -1.5 }}>
          本地生密 · 绝不上传明文密码
        </div>
      </div>

      <div
        style={{
          width: '100%',
          maxWidth: isVertical ? 970 : 1640,
          display: 'grid',
          gridTemplateColumns: isVertical ? '1fr' : '1fr 1fr',
          gap: 22,
        }}
      >
        {shields.map((s, idx) => {
          const sp = spring({ frame: Math.max(0, frame - idx * 18), fps, config: { damping: 15, stiffness: 200 } });
          return (
            <GlassCard
              key={s.k}
              style={{
                padding: isVertical ? '24px 28px' : '28px 32px',
                transform: `scale(${interpolate(sp, [0, 1], [0.94, 1])})`,
                opacity: sp,
                display: 'flex',
                alignItems: 'center',
                gap: 20,
              }}
            >
              <div
                style={{
                  width: 56,
                  height: 56,
                  borderRadius: 18,
                  background: 'linear-gradient(135deg, #2882FF 0%, #6A4BFF 100%)',
                  color: '#fff',
                  fontSize: 28,
                  fontWeight: 900,
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'center',
                  flexShrink: 0,
                }}
              >
                ✓
              </div>
              <div>
                <div style={{ fontSize: isVertical ? 30 : 30, fontWeight: 900, color: '#0F3A7A' }}>{s.k}</div>
                <div style={{ fontSize: isVertical ? 21 : 21, fontWeight: 600, color: '#4B5568', marginTop: 6 }}>{s.v}</div>
              </div>
            </GlassCard>
          );
        })}
      </div>
    </AbsoluteFill>
  );
};

// ---------------- Scene 8: Finale CTA ----------------
const Scene8CTA: React.FC<{ isVertical: boolean }> = ({ isVertical }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const logoPop = spring({ frame, fps, config: { damping: 14, stiffness: 200 } });
  const pulse = 1 + Math.sin(frame / 6) * 0.03;

  return (
    <AbsoluteFill
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        padding: isVertical ? '195px 54px 345px' : '56px 100px 115px',
        textAlign: 'center',
        gap: isVertical ? 26 : 24,
      }}
    >
      <div style={{ transform: `scale(${logoPop})` }}>
        <BrandMark size={isVertical ? 140 : 124} />
      </div>

      <div
        style={{
          fontSize: isVertical ? 98 : 92,
          fontWeight: 900,
          letterSpacing: -2.5,
          background: 'linear-gradient(125deg, #0F3A7A 0%, #247BFF 55%, #6A4BFF 100%)',
          WebkitBackgroundClip: 'text',
          WebkitTextFillColor: 'transparent',
          textShadow: 'none',
        }}
      >
        BlinkDesk
      </div>

      <div style={{ fontSize: isVertical ? 40 : 36, fontWeight: 800, color: '#364766' }}>
        开源免费 · 无广告 · 不限速 · 零隐私泄露
      </div>

      <div style={{ display: 'flex', gap: 18, flexWrap: 'wrap', justifyContent: 'center' }}>
        <GlassCard style={{ padding: '18px 30px', borderRadius: 22 }}>
          <div style={{ fontSize: 16, fontWeight: 700, color: '#64748B' }}>Windows 安装包</div>
          <div style={{ fontSize: isVertical ? 26 : 24, fontWeight: 900, color: '#0F3A7A' }}>Setup.exe 一键安装</div>
        </GlassCard>
        <GlassCard style={{ padding: '18px 30px', borderRadius: 22 }}>
          <div style={{ fontSize: 16, fontWeight: 700, color: '#64748B' }}>Windows 便携版</div>
          <div style={{ fontSize: isVertical ? 26 : 24, fontWeight: 900, color: '#1C6EFF' }}>Portable.zip 解压即用</div>
        </GlassCard>
        <GlassCard style={{ padding: '18px 30px', borderRadius: 22 }}>
          <div style={{ fontSize: 16, fontWeight: 700, color: '#64748B' }}>Android 手机端</div>
          <div style={{ fontSize: isVertical ? 26 : 24, fontWeight: 900, color: '#0E8A4A' }}>官方签名正式版 APK</div>
        </GlassCard>
      </div>

      <div
        style={{
          marginTop: 8,
          transform: `scale(${pulse})`,
          padding: isVertical ? '24px 52px' : '20px 48px',
          borderRadius: 999,
          background: 'linear-gradient(135deg, rgba(50,145,255,0.28) 0%, rgba(92,235,255,0.24) 100%), rgba(255,255,255,0.88)',
          border: '2.5px solid rgba(50,145,255,0.65)',
          boxShadow: '0 22px 48px rgba(40,130,255,0.22)',
          fontSize: isVertical ? 34 : 32,
          fontWeight: 900,
          color: '#0F3A7A',
        }}
      >
        GitHub 搜索 BlinkDesk · 立即开源体验 →
      </div>
    </AbsoluteFill>
  );
};

export const BlinkDeskPromo: React.FC<PromoProps> = ({ variant = 'vertical' }) => {
  const isVertical = variant !== 'landscape16x9';

  return (
    <AbsoluteFill
      style={{
        fontFamily: '"Microsoft YaHei UI", "PingFang SC", "Segoe UI", sans-serif',
      }}
    >
      <AmbientBackdrop isVertical={isVertical} />
      <Audio src={staticFile('audio/bgm.mp3')} volume={0.14} />

      <Sequence from={S1_START} durationInFrames={S1_DUR}>
        <Audio src={staticFile('audio/s1.mp3')} volume={1.0} />
        <Scene1Hook isVertical={isVertical} />
      </Sequence>

      <Sequence from={S2_START} durationInFrames={S2_DUR}>
        <Audio src={staticFile('audio/s2.mp3')} volume={1.0} />
        <Scene2Showcase isVertical={isVertical} />
      </Sequence>

      <Sequence from={S3_START} durationInFrames={S3_DUR}>
        <Audio src={staticFile('audio/s3.mp3')} volume={1.0} />
        <Scene3ThreeWay isVertical={isVertical} />
      </Sequence>

      <Sequence from={S4_START} durationInFrames={S4_DUR}>
        <Audio src={staticFile('audio/s4.mp3')} volume={1.0} />
        <Scene4GpuPipeline isVertical={isVertical} />
      </Sequence>

      <Sequence from={S5_START} durationInFrames={S5_DUR}>
        <Audio src={staticFile('audio/s5.mp3')} volume={1.0} />
        <Scene5Networking isVertical={isVertical} />
      </Sequence>

      <Sequence from={S6_START} durationInFrames={S6_DUR}>
        <Audio src={staticFile('audio/s6.mp3')} volume={1.0} />
        <Scene6Details isVertical={isVertical} />
      </Sequence>

      <Sequence from={S7_START} durationInFrames={S7_DUR}>
        <Audio src={staticFile('audio/s7.mp3')} volume={1.0} />
        <Scene7Security isVertical={isVertical} />
      </Sequence>

      <Sequence from={S8_START} durationInFrames={S8_DUR}>
        <Audio src={staticFile('audio/s8.mp3')} volume={1.0} />
        <Scene8CTA isVertical={isVertical} />
      </Sequence>

      <KineticCaptions cues={CAPTION_CUES} isVertical={isVertical} />
    </AbsoluteFill>
  );
};
