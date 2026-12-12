// SPDX-License-Identifier: GPL-2.0-or-later
#pragma once
#import <IOKit/IOKitLib.h>

// Apple Silicon DCP services, exported by IOKit but absent from the public SDK headers.
// Weak import: a missing DCP API must never prevent the DisplayLink app from launching.
#define G5_WEAK __attribute__((weak_import))
CFTypeRef IODPDeviceCreateWithService(CFAllocatorRef, io_service_t) CF_RETURNS_RETAINED G5_WEAK;
IOReturn IODPDeviceReadDPCD(CFTypeRef, uint32_t, void *, uint32_t) G5_WEAK;
IOReturn IODPDeviceWriteDPCD(CFTypeRef, uint32_t, const void *, uint32_t) G5_WEAK;
CFTypeRef IOAVServiceCreateWithService(CFAllocatorRef, io_service_t) CF_RETURNS_RETAINED G5_WEAK;
IOReturn IOAVServiceCopyEDID(CFTypeRef, CFDataRef *) G5_WEAK;
IOReturn IOAVServiceSetVirtualEDIDMode(CFTypeRef, uint32_t, CFDataRef) G5_WEAK;
#undef G5_WEAK

static inline bool LLDPReadAvailable(void) {
    return IODPDeviceCreateWithService && IODPDeviceReadDPCD;
}

static inline bool LLG5APIsAvailable(void) {
    return LLDPReadAvailable() && IODPDeviceWriteDPCD &&
           IOAVServiceCreateWithService && IOAVServiceCopyEDID && IOAVServiceSetVirtualEDIDMode;
}
