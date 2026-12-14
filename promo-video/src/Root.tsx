import React from 'react';
import { Composition } from 'remotion';
import { BlinkDeskPromo, TOTAL_PROMO_FRAMES } from './BlinkDeskPromo';

export const RemotionRoot: React.FC = () => {
  return (
    <>
      <Composition
        id="BlinkDeskVertical"
        component={BlinkDeskPromo}
        durationInFrames={TOTAL_PROMO_FRAMES}
        fps={30}
        width={1080}
        height={1920}
        defaultProps={{ variant: 'vertical' }}
      />
      <Composition
        id="BlinkDeskLandscape16x9"
        component={BlinkDeskPromo}
        durationInFrames={TOTAL_PROMO_FRAMES}
        fps={30}
        width={1920}
        height={1080}
        defaultProps={{ variant: 'landscape16x9' }}
      />
    </>
  );
};
