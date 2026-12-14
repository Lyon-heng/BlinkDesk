import React from 'react';
import { interpolate, spring, useCurrentFrame, useVideoConfig } from 'remotion';

export interface CaptionCue {
  startFrame: number;
  endFrame: number;
  text: string;
}

export const KineticCaptions: React.FC<{
  cues: CaptionCue[];
  isVertical: boolean;
}> = ({ cues, isVertical }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const active = cues.find((c) => frame >= c.startFrame && frame < c.endFrame);
  if (!active) return null;

  const localFrame = frame - active.startFrame;
  const pop = spring({
    frame: localFrame,
    fps,
    config: { damping: 16, stiffness: 260, mass: 0.7 },
  });
  const scale = interpolate(pop, [0, 1], [0.94, 1]);
  const opacity = interpolate(localFrame, [0, 4], [0, 1], { extrapolateRight: 'clamp' });

  return (
    <div
      style={{
        position: 'absolute',
        left: 0,
        right: 0,
        bottom: isVertical ? 245 : 34,
        display: 'flex',
        justifyContent: 'center',
        padding: isVertical ? '0 52px' : '0 140px',
        zIndex: 50,
        pointerEvents: 'none',
      }}
    >
      <div
        style={{
          transform: `scale(${scale})`,
          opacity,
          padding: isVertical ? '16px 32px' : '12px 30px',
          borderRadius: 999,
          background: 'rgba(15, 39, 86, 0.90)',
          border: '1.5px solid rgba(255, 255, 255, 0.35)',
          boxShadow: '0 16px 36px rgba(15, 39, 86, 0.25)',
          color: '#FFFFFF',
          fontSize: isVertical ? 33 : 29,
          fontWeight: 800,
          textAlign: 'center',
          letterSpacing: 0.3,
          lineHeight: 1.35,
          maxWidth: isVertical ? 960 : 1560,
        }}
      >
        {active.text}
      </div>
    </div>
  );
};
