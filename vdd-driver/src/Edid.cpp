#include "Edid.h"

#include <cstring>

namespace p2p
{
    /*
     * Mode table.  4K120 / 1440p240 exceed the 655.35 MHz EDID detailed-timing
     * pixel clock limit, so they are reported to the OS through
     * EvtIddCxMonitorQueryTargetModes instead of a base-block DTD.
     */
    const ModeDef kModes[] =
    {
        { 1920, 1080, 240, 2080, 1190,  48, 32,  3, 5,  59405 },
        { 2560, 1440, 165, 2640, 1481,   8, 32,  3, 5,  64512 },
        { 2560, 1440, 240, 2640, 1481,   8, 32,  3, 5,  93836 },
        { 3840, 2160, 120, 4000, 2222,   8, 32,  3, 6, 106656 },
        { 3840, 2160,  60, 4000, 2222,   8, 32,  3, 6,  53328 },
        { 1920, 1080,  60, 2200, 1125,  88, 44,  4, 5,  14850 },
        /* Driver-reported modes (the tray FPS toggle uses 60/120). */
        { 1920, 1080, 120, 2200, 1125,  88, 44,  4, 5,  29700 },
        { 2560, 1440, 120, 2720, 1481,  48, 32,  3, 5,  48340 },
        /* Remaining tray resolution presets at 60/120. */
        { 2560, 1440,  60, 2720, 1481,  48, 32,  3, 5,  24170 },
        { 2560, 1600,  60, 2720, 1641,  48, 32,  3, 5,  26781 },
        { 2560, 1600, 120, 2720, 1641,  48, 32,  3, 5,  53562 },
        { 1600,  900,  60, 1800, 1000,  88, 44,  4, 5,  10800 },
        { 1600,  900, 120, 1800, 1000,  88, 44,  4, 5,  21600 },
    };

    const UINT32 kModeCount = sizeof(kModes) / sizeof(kModes[0]);

    namespace
    {
        void PutDtd(BYTE* d, const ModeDef& m)
        {
            const UINT32 pclk = m.PixelClock10kHz;
            const UINT32 hActive = m.Width;
            const UINT32 hBlank = m.HTotal - m.Width;
            const UINT32 vActive = m.Height;
            const UINT32 vBlank = m.VTotal - m.Height;

            d[0] = (BYTE)(pclk & 0xFF);
            d[1] = (BYTE)((pclk >> 8) & 0xFF);
            d[2] = (BYTE)(hActive & 0xFF);
            d[3] = (BYTE)(hBlank & 0xFF);
            d[4] = (BYTE)(((hActive >> 8) << 4) | ((hBlank >> 8) & 0x0F));
            d[5] = (BYTE)(vActive & 0xFF);
            d[6] = (BYTE)(vBlank & 0xFF);
            d[7] = (BYTE)(((vActive >> 8) << 4) | ((vBlank >> 8) & 0x0F));
            d[8] = (BYTE)(m.HFront & 0xFF);
            d[9] = (BYTE)(m.HSync & 0xFF);
            d[10] = (BYTE)(((m.VFront >> 4) << 4) | ((m.VSync >> 4) & 0x0F));
            d[11] = (BYTE)((((m.HFront >> 8) & 0x03) << 6) |
                           (((m.HSync >> 8) & 0x03) << 4) |
                           (m.VFront & 0x0F));
            d[12] = (BYTE)(m.VSync & 0x0F);
            /* Physical size: 27" 16:9 panel, 60 cm x 34 cm. */
            d[13] = 60;
            d[14] = 34;
            d[15] = (BYTE)(((60 >> 8) << 4) | ((34 >> 8) & 0x0F));
            d[16] = 0;
            d[17] = 0;
        }

        /* Bytes 18..: flags, digital separate sync, +h/+v. */
        void PutDtdFlags(BYTE* d)
        {
            d[17] = 0x1A;
        }

        void PutDtdSlot(BYTE* edid, UINT32 slot, const ModeDef& m)
        {
            BYTE* d = edid + 54 + slot * 18;
            PutDtd(d, m);
            PutDtdFlags(d);
        }

        BYTE Checksum(const BYTE* data, UINT32 len)
        {
            BYTE sum = 0;
            for (UINT32 i = 0; i < len; ++i)
            {
                sum = (BYTE)(sum + data[i]);
            }
            return (BYTE)(0x100 - sum);
        }
    }

    void BuildEdid(UINT32 Profile, BYTE out[128])
    {
        static const UINT32 kOrder[3][4] =
        {
            { 0, 1, 4, 5 }, /* competitive: 1080p240 */
            { 1, 0, 4, 5 }, /* balanced:    1440p165 */
            { 4, 0, 1, 5 }, /* quality:     4K60 (4K120 is target-mode only) */
        };

        const UINT32 profile = (Profile < 3) ? Profile : 0;
        memset(out, 0, 128);

        /* Header */
        static const BYTE kHeader[8] = { 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00 };
        memcpy(out, kHeader, sizeof(kHeader));

        /* Manufacturer "AGT" (A=1, G=7, T=20), big endian. */
        const UINT16 mfg = (UINT16)((1 << 10) | (7 << 5) | 20);
        out[8] = (BYTE)((mfg >> 8) & 0xFF);
        out[9] = (BYTE)(mfg & 0xFF);

        /* Product code 0x1010, serial 0x00000001. */
        out[10] = 0x10;
        out[11] = 0x10;
        out[12] = 0x00;
        out[13] = 0x00;
        out[14] = 0x00;
        out[15] = 0x01;

        /* Week 1, model year 2026 (stored as year-1990). */
        out[16] = 1;
        out[17] = 36;
        out[18] = 1;     /* EDID 1.4 */
        out[19] = 4;

        out[20] = 0x80;  /* Digital input, 8bpc */
        out[21] = 60;    /* 60 cm */
        out[22] = 34;    /* 34 cm */
        out[23] = 0x78;  /* gamma 2.2 */
        out[24] = 0x0A;  /* RGB + preferred timing mode */

        /* sRGB chromaticity coordinates. */
        static const BYTE kChroma[10] =
            { 0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54 };
        memcpy(out + 25, kChroma, sizeof(kChroma));

        /* No established timings, all standard timing slots unused. */
        memset(out + 35, 0, 3);
        for (UINT32 i = 0; i < 8; ++i)
        {
            out[38 + i * 2] = 0x01;
            out[38 + i * 2 + 1] = 0x01;
        }

        for (UINT32 slot = 0; slot < 4; ++slot)
        {
            PutDtdSlot(out, slot, kModes[kOrder[profile][slot]]);
        }

        out[126] = 0; /* no extension blocks */
        out[127] = Checksum(out, 127);
    }

    bool IsOurEdid(const BYTE* edid, UINT32 edidSize)
    {
        if (edid == nullptr || edidSize < 128)
        {
            return false;
        }
        static const BYTE kHeader[8] = { 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00 };
        if (memcmp(edid, kHeader, sizeof(kHeader)) != 0)
        {
            return false;
        }
        /* Manufacturer "AGT" */
        return edid[8] == 0x04 && edid[9] == 0xF4;
    }

    UINT32 PreferredModeFromEdid(const BYTE* edid, UINT32 edidSize)
    {
        if (!IsOurEdid(edid, edidSize))
        {
            return 0;
        }

        const BYTE* d = edid + 54;
        const UINT32 pclk = (UINT32)d[0] | ((UINT32)d[1] << 8);
        const UINT32 hActive = (UINT32)d[2] | (((UINT32)(d[4] >> 4)) << 8);
        const UINT32 vActive = (UINT32)d[5] | (((UINT32)(d[7] >> 4)) << 8);
        if (pclk == 0 || hActive == 0 || vActive == 0)
        {
            return 0;
        }

        UINT32 best = 0;
        UINT32 bestDelta = 0xFFFFFFFF;
        for (UINT32 i = 0; i < kModeCount; ++i)
        {
            if (kModes[i].Width != hActive || kModes[i].Height != vActive)
            {
                continue;
            }
            const UINT32 delta = (kModes[i].PixelClock10kHz > pclk)
                ? (kModes[i].PixelClock10kHz - pclk)
                : (pclk - kModes[i].PixelClock10kHz);
            if (delta < bestDelta)
            {
                bestDelta = delta;
                best = i;
            }
        }
        return best;
    }

    UINT32 FindMode(UINT32 width, UINT32 height, UINT32 refresh)
    {
        for (UINT32 i = 0; i < kModeCount; ++i)
        {
            if (kModes[i].Width == width && kModes[i].Height == height &&
                kModes[i].Refresh == refresh)
            {
                return i;
            }
        }
        return kModeCount;
    }
}
