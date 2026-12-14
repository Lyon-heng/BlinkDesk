#pragma once

#include <windows.h>

namespace p2p
{
    struct ModeDef
    {
        UINT32 Width;
        UINT32 Height;
        UINT32 Refresh;
        UINT32 HTotal;
        UINT32 VTotal;
        UINT16 HFront;
        UINT16 HSync;
        UINT16 VFront;
        UINT16 VSync;
        UINT32 PixelClock10kHz;
    };

    /* Fixed mode order shared with pc-capture/src/vdd_native.rs. */
    extern const ModeDef kModes[];
    extern const UINT32 kModeCount;

    /* Build the 128-byte base EDID for a profile (0..2). */
    void BuildEdid(UINT32 Profile, BYTE OutEdid[128]);

    /* Preferred mode index (into kModes) encoded in EDID DTD1. */
    UINT32 PreferredModeFromEdid(const BYTE* Edid, UINT32 EdidSize);

    /* Best matching mode index for a (w,h,refresh) request, or kModeCount. */
    UINT32 FindMode(UINT32 Width, UINT32 Height, UINT32 Refresh);

    bool IsOurEdid(const BYTE* Edid, UINT32 EdidSize);
}
