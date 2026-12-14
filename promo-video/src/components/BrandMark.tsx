import React from 'react';

export const BrandMark: React.FC<{ size?: number }> = ({ size = 80 }) => (
  <svg width={size} height={size} viewBox="0 0 64 64" fill="none">
    <defs>
      <linearGradient id="bd_grad" x1="0" y1="64" x2="64" y2="0" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#2882FF" />
        <stop offset="52%" stopColor="#3291FF" />
        <stop offset="100%" stopColor="#5CEBFF" />
      </linearGradient>
    </defs>
    <rect width="64" height="64" rx="18" fill="url(#bd_grad)" />
    <rect
      x="13"
      y="16"
      width="38"
      height="27"
      rx="6"
      fill="rgba(255,255,255,0.28)"
      stroke="#FFFFFF"
      strokeWidth="2.6"
    />
    <path d="M25 49H39" stroke="#FFFFFF" strokeWidth="3" strokeLinecap="round" />
    <path d="M35 28L47 36L40 38L43 44L39.5 45.5L36.5 39.5L32 43L35 28Z" fill="#FFFFFF" />
  </svg>
);

export const GlassCard: React.FC<{
  children: React.ReactNode;
  style?: React.CSSProperties;
}> = ({ children, style }) => (
  <div
    style={{
      borderRadius: 28,
      background: 'rgba(255, 255, 255, 0.76)',
      border: '2px solid rgba(255, 255, 255, 0.96)',
      boxShadow:
        '0 24px 56px rgba(20, 52, 110, 0.12), inset 0 2px 0 rgba(255, 255, 255, 0.98)',
      backdropFilter: 'blur(24px)',
      ...style,
    }}
  >
    {children}
  </div>
);
