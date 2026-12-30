//! The part of NVIDIA's `nvEncodeAPI.h` (Video Codec SDK 12.1) that is used here, field for field and by its own names.
//!
//! Taken from the bindings in the crate nvidia-video-codec-sdk 0.4.0, (c) 2023 Viliam Vadocz, MIT, which bindgen made from the
//! header, (c) 2010-2023 NVIDIA Corporation, MIT; both texts are in `licenses/NVENC-MIT.txt`. Changed: only what is used is left,
//! enums are plain numbers and bit fields one word with masks. The asserts at the end hold every size, offset, mask and version
//! against what a C compiler makes of the header itself.
#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals)]
use std::ffi::{c_char, c_void};
use windows::core::GUID;

pub const NVENCAPI_VERSION: u32 = 12 | 1 << 24;
/// What `NvEncodeAPIGetMaxSupportedVersion` must reach: there the major is above the minor's four bits.
pub const NEEDED: u32 = 12 << 4 | 1;
const fn version(n: u32) -> u32 { NVENCAPI_VERSION | n << 16 | 7 << 28 }
/// The structs that were changed since carry one more bit.
const fn version_new(n: u32) -> u32 { version(n) | 1 << 31 }
pub const NV_ENC_CAPS_PARAM_VER: u32 = version(1);
pub const NV_ENC_CREATE_BITSTREAM_BUFFER_VER: u32 = version(1);
pub const NV_ENC_RC_PARAMS_VER: u32 = version(1);
pub const NV_ENC_CONFIG_VER: u32 = version_new(8);
pub const NV_ENC_INITIALIZE_PARAMS_VER: u32 = version_new(6);
pub const NV_ENC_RECONFIGURE_PARAMS_VER: u32 = version_new(1);
pub const NV_ENC_PRESET_CONFIG_VER: u32 = version_new(4);
pub const NV_ENC_PIC_PARAMS_VER: u32 = version_new(6);
pub const NV_ENC_LOCK_BITSTREAM_VER: u32 = version_new(1);
pub const NV_ENC_MAP_INPUT_RESOURCE_VER: u32 = version(4);
pub const NV_ENC_REGISTER_RESOURCE_VER: u32 = version(4);
pub const NV_ENC_SEQUENCE_PARAM_PAYLOAD_VER: u32 = version(1);
pub const NV_ENC_EVENT_PARAMS_VER: u32 = version(1);
pub const NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER: u32 = version(1);
pub const NV_ENCODE_API_FUNCTION_LIST_VER: u32 = version(2);

pub type NVENCSTATUS = i32;
pub const NV_ENC_SUCCESS: NVENCSTATUS = 0;
pub const NV_ENC_ERR_DEVICE_NOT_EXIST: NVENCSTATUS = 5;
pub const NV_ENC_ERR_NEED_MORE_INPUT: NVENCSTATUS = 17;
pub const NV_ENC_ERR_ENCODER_BUSY: NVENCSTATUS = 18;
/// The statuses' names, from 0 on.
pub const STATUS: [&str; 27] = ["SUCCESS", "NO_ENCODE_DEVICE", "UNSUPPORTED_DEVICE", "INVALID_ENCODERDEVICE", "INVALID_DEVICE", "DEVICE_NOT_EXIST", "INVALID_PTR", "INVALID_EVENT", "INVALID_PARAM",
    "INVALID_CALL", "OUT_OF_MEMORY", "ENCODER_NOT_INITIALIZED", "UNSUPPORTED_PARAM", "LOCK_BUSY", "NOT_ENOUGH_BUFFER", "INVALID_VERSION", "MAP_FAILED", "NEED_MORE_INPUT", "ENCODER_BUSY",
    "EVENT_NOT_REGISTERD", "GENERIC", "INCOMPATIBLE_CLIENT_KEY", "UNIMPLEMENTED", "RESOURCE_REGISTER_FAILED", "RESOURCE_NOT_REGISTERED", "RESOURCE_NOT_MAPPED", "NEED_MORE_OUTPUT"];

pub const NV_ENC_CODEC_H264_GUID: GUID = GUID::from_u128(0x6bc82762_4e63_4ca4_aa85_1e50f321f6bf);
pub const NV_ENC_CODEC_HEVC_GUID: GUID = GUID::from_u128(0x790cdc88_4522_4d7b_9425_bda9975f7603);
pub const NV_ENC_CODEC_AV1_GUID: GUID = GUID::from_u128(0x0a352289_0aa7_4759_862d_5d15cd16d254);
pub const NV_ENC_H264_PROFILE_HIGH_GUID: GUID = GUID::from_u128(0xe7cbc309_4f7a_4b89_af2a_d537c92be310);
pub const NV_ENC_HEVC_PROFILE_MAIN_GUID: GUID = GUID::from_u128(0xb514c39a_b55b_40fa_878f_f1253b4dfdec);
pub const NV_ENC_HEVC_PROFILE_MAIN10_GUID: GUID = GUID::from_u128(0xfa4d2b6c_3a5b_411a_8018_0a3f5e3c9be5);
pub const NV_ENC_AV1_PROFILE_MAIN_GUID: GUID = GUID::from_u128(0x5f2a39f5_f14e_4f95_9a9e_b76d568fcf97);
/// P1 (fastest) to P5.
pub const PRESETS: [GUID; 5] = [
    GUID::from_u128(0xfc0a8d3e_45f8_4cf8_80c7_298871590ebf),
    GUID::from_u128(0xf581cfb8_88d6_4381_93f0_df13f9c27dab),
    GUID::from_u128(0x36850110_3a07_441f_94d5_3670631f91f6),
    GUID::from_u128(0x90a7b826_df06_4862_b9d2_cd6d73a08681),
    GUID::from_u128(0x21c6e6b4_297a_4cba_998f_b6cbde72ade3),
];

pub const NV_ENC_DEVICE_TYPE_DIRECTX: u32 = 0;
pub const NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX: u32 = 0;
pub const NV_ENC_INPUT_IMAGE: u32 = 0;
pub const NV_ENC_TUNING_INFO_HIGH_QUALITY: u32 = 1;
pub const NV_ENC_PARAMS_FRAME_FIELD_MODE_FRAME: u32 = 1;
pub const NV_ENC_PARAMS_RC_VBR: u32 = 1;
pub const NV_ENC_PARAMS_RC_CBR: u32 = 2;
pub const NV_ENC_MULTI_PASS_DISABLED: u32 = 0;
pub const NV_ENC_TWO_PASS_QUARTER_RESOLUTION: u32 = 1;
pub const NV_ENC_BFRAME_REF_MODE_DISABLED: u32 = 0;
pub const NV_ENC_BFRAME_REF_MODE_MIDDLE: u32 = 2;
pub const NV_ENC_LEVEL_AUTOSELECT: u32 = 0;
pub const NV_ENC_LEVEL_AV1_AUTOSELECT: u32 = 24;
pub const NV_ENC_BUFFER_FORMAT_NV12: u32 = 1;
pub const NV_ENC_BUFFER_FORMAT_YUV420_10BIT: u32 = 0x1_0000;
pub const NV_ENC_BUFFER_FORMAT_ARGB: u32 = 0x100_0000;
pub const NV_ENC_PIC_STRUCT_FRAME: u32 = 1;
pub const NV_ENC_PIC_TYPE_IDR: u32 = 3;
pub const NV_ENC_PIC_FLAG_FORCEIDR: u32 = 2;
pub const NV_ENC_PIC_FLAG_EOS: u32 = 8;
pub const NV_ENC_CAPS_NUM_MAX_BFRAMES: u32 = 0;
pub const NV_ENC_CAPS_WIDTH_MAX: u32 = 16;
pub const NV_ENC_CAPS_HEIGHT_MAX: u32 = 17;
pub const NV_ENC_CAPS_SUPPORT_CUSTOM_VBV_BUF_SIZE: u32 = 26;
pub const NV_ENC_CAPS_ASYNC_ENCODE_SUPPORT: u32 = 30;
pub const NV_ENC_CAPS_MB_PER_SEC_MAX: u32 = 32;
pub const NV_ENC_CAPS_SUPPORT_10BIT_ENCODE: u32 = 39;
pub const NV_ENC_CAPS_SUPPORT_BFRAME_REF_MODE: u32 = 43;

// Bits of NV_ENC_RC_PARAMS::flags.
pub const RC_enableMinQP: u32 = 1;
pub const RC_enableMaxQP: u32 = 2;
pub const RC_enableAQ: u32 = 8;
pub const RC_enableLookahead: u32 = 0x20;
pub const RC_enableTemporalAQ: u32 = 0x100;
pub const RC_zeroReorderDelay: u32 = 0x200;
pub const RC_aqStrength: u32 = 0xf000;
// Of NV_ENC_CONFIG_H264::flags.
pub const H264_outputAUD: u32 = 0x40;
pub const H264_disableSPSPPS: u32 = 0x80;
pub const H264_repeatSPSPPS: u32 = 0x1000;
pub const H264_enableFillerDataInsertion: u32 = 0x2_0000;
// Of NV_ENC_CONFIG_HEVC::flags.
pub const HEVC_outputAUD: u32 = 0x10;
pub const HEVC_disableSPSPPS: u32 = 0x40;
pub const HEVC_repeatSPSPPS: u32 = 0x80;
pub const HEVC_chromaFormatIDC: u32 = 0x600;
pub const HEVC_pixelBitDepthMinus8: u32 = 0x3800;
pub const HEVC_enableFillerDataInsertion: u32 = 0x4000;
// Of NV_ENC_CONFIG_AV1::flags.
pub const AV1_outputAnnexBFormat: u32 = 1;
pub const AV1_disableSeqHdr: u32 = 0x10;
pub const AV1_repeatSeqHdr: u32 = 0x20;
pub const AV1_chromaFormatIDC: u32 = 0x180;
pub const AV1_enableBitstreamPadding: u32 = 0x200;
pub const AV1_inputPixelBitDepthMinus8: u32 = 0x7000;
pub const AV1_pixelBitDepthMinus8: u32 = 0x3_8000;
/// `value` in the place of a mask.
pub const fn bits(mask: u32, value: u32) -> u32 { (value << mask.trailing_zeros()) & mask }

pub type NV_ENC_INPUT_PTR = *mut c_void;
pub type NV_ENC_OUTPUT_PTR = *mut c_void;
pub type NV_ENC_REGISTERED_PTR = *mut c_void;

/// A struct as the API wants it: all zero but its version.
macro_rules! structs { ($($(#[$m:meta])* $name:ident $(= $ver:ident)? { $($field:ident: $t:ty),* $(,)? })*) => { $(
    $(#[$m])* #[repr(C)] #[derive(Clone, Copy)] pub struct $name { $(pub $field: $t),* }
    $(#[allow(dead_code)] impl $name {
        // Numbers, pointers and arrays of them: all zero is a value of each.
        pub fn new() -> $name { let mut s: $name = unsafe { std::mem::zeroed() }; s.version = $ver; s }
        /// On the heap from the start: some are kilobytes long.
        pub fn boxed() -> Box<$name> { let mut s: Box<$name> = unsafe { Box::new_zeroed().assume_init() }; s.version = $ver; s }
    })?
)* } }
structs! {
    NV_ENC_CAPS_PARAM = NV_ENC_CAPS_PARAM_VER { version: u32, capsToQuery: u32, reserved: [u32; 62] }
    NV_ENC_CREATE_BITSTREAM_BUFFER = NV_ENC_CREATE_BITSTREAM_BUFFER_VER {
        version: u32, size: u32, memoryHeap: u32, reserved: u32, bitstreamBuffer: NV_ENC_OUTPUT_PTR, bitstreamBufferPtr: *mut c_void, reserved1: [u32; 58],
        reserved2: [*mut c_void; 64],
    }
    NV_ENC_QP { qpInterP: u32, qpInterB: u32, qpIntra: u32 }
    NV_ENC_RC_PARAMS = NV_ENC_RC_PARAMS_VER {
        version: u32, rateControlMode: u32, constQP: NV_ENC_QP, averageBitRate: u32, maxBitRate: u32, vbvBufferSize: u32, vbvInitialDelay: u32, flags: u32, minQP: NV_ENC_QP,
        maxQP: NV_ENC_QP, initialRCQP: NV_ENC_QP, temporallayerIdxMask: u32, temporalLayerQP: [u8; 8], targetQuality: u8, targetQualityLSB: u8, lookaheadDepth: u16,
        lowDelayKeyFrameScale: u8, yDcQPIndexOffset: i8, uDcQPIndexOffset: i8, vDcQPIndexOffset: i8, qpMapMode: u32, multiPass: u32, alphaLayerBitrateRatio: u32, cbQPIndexOffset: i8,
        crQPIndexOffset: i8, reserved2: u16, reserved: [u32; 4],
    }
    NV_ENC_CONFIG_H264_VUI_PARAMETERS {
        overscanInfoPresentFlag: u32, overscanInfo: u32, videoSignalTypePresentFlag: u32, videoFormat: u32, videoFullRangeFlag: u32, colourDescriptionPresentFlag: u32,
        colourPrimaries: u32, transferCharacteristics: u32, colourMatrix: u32, chromaSampleLocationFlag: u32, chromaSampleLocationTop: u32, chromaSampleLocationBot: u32,
        bitstreamRestrictionFlag: u32, timingInfoPresentFlag: u32, numUnitInTicks: u32, timeScale: u32, reserved: [u32; 12],
    }
    NV_ENC_CONFIG_H264 {
        flags: u32, level: u32, idrPeriod: u32, separateColourPlaneFlag: u32, disableDeblockingFilterIDC: u32, numTemporalLayers: u32, spsId: u32, ppsId: u32,
        adaptiveTransformMode: u32, fmoMode: u32, bdirectMode: u32, entropyCodingMode: u32, stereoMode: u32, intraRefreshPeriod: u32, intraRefreshCnt: u32, maxNumRefFrames: u32,
        sliceMode: u32, sliceModeData: u32, h264VUIParameters: NV_ENC_CONFIG_H264_VUI_PARAMETERS, ltrNumFrames: u32, ltrTrustMode: u32, chromaFormatIDC: u32, maxTemporalLayers: u32,
        useBFramesAsRef: u32, numRefL0: u32, numRefL1: u32, reserved1: [u32; 267], reserved2: [*mut c_void; 64],
    }
    NV_ENC_CONFIG_HEVC {
        level: u32, tier: u32, minCUSize: u32, maxCUSize: u32, flags: u32, idrPeriod: u32, intraRefreshPeriod: u32, intraRefreshCnt: u32, maxNumRefFramesInDPB: u32,
        ltrNumFrames: u32, vpsId: u32, spsId: u32, ppsId: u32, sliceMode: u32, sliceModeData: u32, maxTemporalLayersMinus1: u32, hevcVUIParameters: NV_ENC_CONFIG_H264_VUI_PARAMETERS,
        ltrTrustMode: u32, useBFramesAsRef: u32, numRefL0: u32, numRefL1: u32, reserved1: [u32; 214], reserved2: [*mut c_void; 64],
    }
    NV_ENC_CONFIG_AV1 {
        level: u32, tier: u32, minPartSize: u32, maxPartSize: u32, flags: u32, idrPeriod: u32, intraRefreshPeriod: u32, intraRefreshCnt: u32, maxNumRefFramesInDPB: u32,
        numTileColumns: u32, numTileRows: u32, tileWidths: *mut u32, tileHeights: *mut u32, maxTemporalLayersMinus1: u32, colorPrimaries: u32, transferCharacteristics: u32,
        matrixCoefficients: u32, colorRange: u32, chromaSamplePosition: u32, useBFramesAsRef: u32, filmGrainParams: *mut c_void, numFwdRefs: u32, numBwdRefs: u32,
        reserved1: [u32; 235], reserved2: [*mut c_void; 62],
    }
    NV_ENC_CONFIG = NV_ENC_CONFIG_VER {
        version: u32, profileGUID: GUID, gopLength: u32, frameIntervalP: i32, monoChromeEncoding: u32, frameFieldMode: u32, mvPrecision: u32, rcParams: NV_ENC_RC_PARAMS,
        encodeCodecConfig: NV_ENC_CODEC_CONFIG, reserved: [u32; 278], reserved2: [*mut c_void; 64],
    }
    NV_ENC_INITIALIZE_PARAMS = NV_ENC_INITIALIZE_PARAMS_VER {
        version: u32, encodeGUID: GUID, presetGUID: GUID, encodeWidth: u32, encodeHeight: u32, darWidth: u32, darHeight: u32, frameRateNum: u32, frameRateDen: u32,
        enableEncodeAsync: u32, enablePTD: u32, flags: u32, privDataSize: u32, privData: *mut c_void, encodeConfig: *mut NV_ENC_CONFIG, maxEncodeWidth: u32, maxEncodeHeight: u32,
        maxMEHintCountsPerBlock: [[u32; 4]; 2], tuningInfo: u32, bufferFormat: u32, numStateBuffers: u32, outputStatsLevel: u32, reserved: [u32; 285], reserved2: [*mut c_void; 64],
    }
    NV_ENC_RECONFIGURE_PARAMS = NV_ENC_RECONFIGURE_PARAMS_VER { version: u32, reInitEncodeParams: NV_ENC_INITIALIZE_PARAMS, flags: u32, padding: u32 }
    NV_ENC_PRESET_CONFIG = NV_ENC_PRESET_CONFIG_VER { version: u32, presetCfg: NV_ENC_CONFIG, reserved1: [u32; 255], reserved2: [*mut c_void; 64] }
    NV_ENC_PIC_PARAMS = NV_ENC_PIC_PARAMS_VER {
        version: u32, inputWidth: u32, inputHeight: u32, inputPitch: u32, encodePicFlags: u32, frameIdx: u32, inputTimeStamp: u64, inputDuration: u64, inputBuffer: NV_ENC_INPUT_PTR,
        outputBitstream: NV_ENC_OUTPUT_PTR, completionEvent: *mut c_void, bufferFmt: u32, pictureStruct: u32, pictureType: u32, codecPicParams: NV_ENC_CODEC_PIC_PARAMS,
        meHintCountsPerBlock: [[u32; 4]; 2], meExternalHints: *mut c_void, reserved1: [u32; 6], reserved2: [*mut c_void; 2], qpDeltaMap: *mut c_void, qpDeltaMapSize: u32,
        reservedBitFields: u32, meHintRefPicDist: [u16; 2], alphaBuffer: NV_ENC_INPUT_PTR, meExternalSbHints: *mut c_void, meSbHintsCount: u32, stateBufferIdx: u32,
        outputReconBuffer: NV_ENC_OUTPUT_PTR, reserved3: [u32; 284], reserved4: [*mut c_void; 57],
    }
    NV_ENC_LOCK_BITSTREAM = NV_ENC_LOCK_BITSTREAM_VER {
        version: u32, flags: u32, outputBitstream: *mut c_void, sliceOffsets: *mut u32, frameIdx: u32, hwEncodeStatus: u32, numSlices: u32, bitstreamSizeInBytes: u32,
        outputTimeStamp: u64, outputDuration: u64, bitstreamBufferPtr: *mut c_void, pictureType: u32, pictureStruct: u32, frameAvgQP: u32, frameSatd: u32, ltrFrameIdx: u32,
        ltrFrameBitmap: u32, temporalId: u32, intraMBCount: u32, interMBCount: u32, averageMVX: i32, averageMVY: i32, alphaLayerSizeInBytes: u32, outputStatsPtrSize: u32,
        outputStatsPtr: *mut c_void, frameIdxDisplay: u32, reserved1: [u32; 220], reserved2: [*mut c_void; 63], reservedInternal: [u32; 8],
    }
    NV_ENC_MAP_INPUT_RESOURCE = NV_ENC_MAP_INPUT_RESOURCE_VER {
        version: u32, subResourceIndex: u32, inputResource: *mut c_void, registeredResource: NV_ENC_REGISTERED_PTR, mappedResource: NV_ENC_INPUT_PTR, mappedBufferFmt: u32,
        reserved1: [u32; 251], reserved2: [*mut c_void; 63],
    }
    NV_ENC_REGISTER_RESOURCE = NV_ENC_REGISTER_RESOURCE_VER {
        version: u32, resourceType: u32, width: u32, height: u32, pitch: u32, subResourceIndex: u32, resourceToRegister: *mut c_void, registeredResource: NV_ENC_REGISTERED_PTR,
        bufferFormat: u32, bufferUsage: u32, pInputFencePoint: *mut c_void, chromaOffset: [u32; 2], reserved1: [u32; 245], reserved2: [*mut c_void; 61],
    }
    NV_ENC_SEQUENCE_PARAM_PAYLOAD = NV_ENC_SEQUENCE_PARAM_PAYLOAD_VER {
        version: u32, inBufferSize: u32, spsId: u32, ppsId: u32, spsppsBuffer: *mut c_void, outSPSPPSPayloadSize: *mut u32, reserved: [u32; 250], reserved2: [*mut c_void; 64],
    }
    NV_ENC_EVENT_PARAMS = NV_ENC_EVENT_PARAMS_VER { version: u32, reserved: u32, completionEvent: *mut c_void, reserved1: [u32; 253], reserved2: [*mut c_void; 64] }
    NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER {
        version: u32, deviceType: u32, device: *mut c_void, reserved: *mut c_void, apiVersion: u32, reserved1: [u32; 253], reserved2: [*mut c_void; 64],
    }
}
#[repr(C)]
#[derive(Clone, Copy)]
pub union NV_ENC_CODEC_CONFIG { pub h264Config: NV_ENC_CONFIG_H264, pub hevcConfig: NV_ENC_CONFIG_HEVC, pub av1Config: NV_ENC_CONFIG_AV1, pub reserved: [u32; 320] }
/// Never written here: only its size matters, H.264's part being the largest.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub struct NV_ENC_CODEC_PIC_PARAMS { pub reserved: [u32; 388] }

type With<T> = Option<unsafe extern "system" fn(*mut c_void, *mut T) -> NVENCSTATUS>;
type Other = Option<unsafe extern "system" fn()>;
/// The driver's functions; those not used here are left untyped.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NV_ENCODE_API_FUNCTION_LIST {
    pub version: u32,
    pub reserved: u32,
    pub nvEncOpenEncodeSession: Other,
    pub nvEncGetEncodeGUIDCount: Other,
    pub nvEncGetEncodeProfileGUIDCount: Other,
    pub nvEncGetEncodeProfileGUIDs: Other,
    pub nvEncGetEncodeGUIDs: Other,
    pub nvEncGetInputFormatCount: Other,
    pub nvEncGetInputFormats: Other,
    pub nvEncGetEncodeCaps: Option<unsafe extern "system" fn(*mut c_void, GUID, *mut NV_ENC_CAPS_PARAM, *mut i32) -> NVENCSTATUS>,
    pub nvEncGetEncodePresetCount: Other,
    pub nvEncGetEncodePresetGUIDs: Other,
    pub nvEncGetEncodePresetConfig: Other,
    pub nvEncInitializeEncoder: With<NV_ENC_INITIALIZE_PARAMS>,
    pub nvEncCreateInputBuffer: Other,
    pub nvEncDestroyInputBuffer: Other,
    pub nvEncCreateBitstreamBuffer: With<NV_ENC_CREATE_BITSTREAM_BUFFER>,
    pub nvEncDestroyBitstreamBuffer: With<c_void>,
    pub nvEncEncodePicture: With<NV_ENC_PIC_PARAMS>,
    pub nvEncLockBitstream: With<NV_ENC_LOCK_BITSTREAM>,
    pub nvEncUnlockBitstream: With<c_void>,
    pub nvEncLockInputBuffer: Other,
    pub nvEncUnlockInputBuffer: Other,
    pub nvEncGetEncodeStats: Other,
    pub nvEncGetSequenceParams: With<NV_ENC_SEQUENCE_PARAM_PAYLOAD>,
    pub nvEncRegisterAsyncEvent: With<NV_ENC_EVENT_PARAMS>,
    pub nvEncUnregisterAsyncEvent: With<NV_ENC_EVENT_PARAMS>,
    pub nvEncMapInputResource: With<NV_ENC_MAP_INPUT_RESOURCE>,
    pub nvEncUnmapInputResource: With<c_void>,
    pub nvEncDestroyEncoder: Option<unsafe extern "system" fn(*mut c_void) -> NVENCSTATUS>,
    pub nvEncInvalidateRefFrames: Other,
    pub nvEncOpenEncodeSessionEx: Option<unsafe extern "system" fn(*mut NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS, *mut *mut c_void) -> NVENCSTATUS>,
    pub nvEncRegisterResource: With<NV_ENC_REGISTER_RESOURCE>,
    pub nvEncUnregisterResource: With<c_void>,
    pub nvEncReconfigureEncoder: With<NV_ENC_RECONFIGURE_PARAMS>,
    pub reserved1: *mut c_void,
    pub nvEncCreateMVBuffer: Other,
    pub nvEncDestroyMVBuffer: Other,
    pub nvEncRunMotionEstimationOnly: Other,
    pub nvEncGetLastErrorString: Option<unsafe extern "system" fn(*mut c_void) -> *const c_char>,
    pub nvEncSetIOCudaStreams: Other,
    pub nvEncGetEncodePresetConfigEx: Option<unsafe extern "system" fn(*mut c_void, GUID, GUID, u32, *mut NV_ENC_PRESET_CONFIG) -> NVENCSTATUS>,
    pub nvEncGetSequenceParamEx: Other,
    pub nvEncRestoreEncoderState: Other,
    pub nvEncLookaheadPicture: Other,
    pub reserved2: [*mut c_void; 275],
}

// What a C compiler says of the header.
macro_rules! hold { ($($t:ident $size:literal $align:literal { $($f:ident $at:literal),* })*) => { $(const _: () = {
    assert!(size_of::<$t>() == $size && align_of::<$t>() == $align);
    $(assert!(std::mem::offset_of!($t, $f) == $at);)*
};)* } }
hold! {
    NV_ENC_CAPS_PARAM 256 4 { version 0, capsToQuery 4, reserved 8 }
    NV_ENC_CREATE_BITSTREAM_BUFFER 776 8 { version 0, size 4, memoryHeap 8, bitstreamBuffer 16, bitstreamBufferPtr 24, reserved1 32, reserved2 264 }
    NV_ENC_RC_PARAMS 128 4 { version 0, rateControlMode 4, constQP 8, averageBitRate 20, maxBitRate 24, vbvBufferSize 28, vbvInitialDelay 32, flags 36, minQP 40, maxQP 52, initialRCQP 64, temporallayerIdxMask 76, temporalLayerQP 80, targetQuality 88, targetQualityLSB 89, lookaheadDepth 90, lowDelayKeyFrameScale 92, qpMapMode 96, multiPass 100, alphaLayerBitrateRatio 104, reserved 112 }
    NV_ENC_CONFIG_H264_VUI_PARAMETERS 112 4 { overscanInfoPresentFlag 0, videoSignalTypePresentFlag 8, videoFormat 12, videoFullRangeFlag 16, colourDescriptionPresentFlag 20, colourPrimaries 24, transferCharacteristics 28, colourMatrix 32, chromaSampleLocationFlag 36, bitstreamRestrictionFlag 48, timingInfoPresentFlag 52, numUnitInTicks 56, timeScale 60, reserved 64 }
    NV_ENC_CONFIG_H264 1792 8 { flags 0, level 4, idrPeriod 8, adaptiveTransformMode 32, entropyCodingMode 44, maxNumRefFrames 60, sliceMode 64, sliceModeData 68, h264VUIParameters 72, chromaFormatIDC 192, maxTemporalLayers 196, useBFramesAsRef 200, numRefL0 204, reserved1 212, reserved2 1280 }
    NV_ENC_CONFIG_HEVC 1560 8 { level 0, tier 4, minCUSize 8, maxCUSize 12, flags 16, idrPeriod 20, maxNumRefFramesInDPB 32, sliceMode 52, hevcVUIParameters 64, ltrTrustMode 176, useBFramesAsRef 180, numRefL0 184, reserved1 192, reserved2 1048 }
    NV_ENC_CONFIG_AV1 1552 8 { level 0, tier 4, minPartSize 8, maxPartSize 12, flags 16, idrPeriod 20, maxNumRefFramesInDPB 32, numTileColumns 36, tileWidths 48, tileHeights 56, maxTemporalLayersMinus1 64, colorPrimaries 68, transferCharacteristics 72, matrixCoefficients 76, colorRange 80, chromaSamplePosition 84, useBFramesAsRef 88, filmGrainParams 96, numFwdRefs 104, numBwdRefs 108, reserved1 112, reserved2 1056 }
    NV_ENC_CODEC_CONFIG 1792 8 {}
    NV_ENC_CONFIG 3584 8 { version 0, profileGUID 4, gopLength 20, frameIntervalP 24, monoChromeEncoding 28, frameFieldMode 32, mvPrecision 36, rcParams 40, encodeCodecConfig 168, reserved 1960, reserved2 3072 }
    NV_ENC_INITIALIZE_PARAMS 1808 8 { version 0, encodeGUID 4, presetGUID 20, encodeWidth 36, encodeHeight 40, darWidth 44, darHeight 48, frameRateNum 52, frameRateDen 56, enableEncodeAsync 60, enablePTD 64, flags 68, privDataSize 72, privData 80, encodeConfig 88, maxEncodeWidth 96, maxEncodeHeight 100, maxMEHintCountsPerBlock 104, tuningInfo 136, bufferFormat 140, numStateBuffers 144, outputStatsLevel 148, reserved 152, reserved2 1296 }
    NV_ENC_RECONFIGURE_PARAMS 1824 8 { version 0, reInitEncodeParams 8, flags 1816 }
    NV_ENC_PRESET_CONFIG 5128 8 { version 0, presetCfg 8, reserved1 3592, reserved2 4616 }
    NV_ENC_CODEC_PIC_PARAMS 1552 8 {}
    NV_ENC_PIC_PARAMS 3360 8 { version 0, inputWidth 4, inputHeight 8, inputPitch 12, encodePicFlags 16, frameIdx 20, inputTimeStamp 24, inputDuration 32, inputBuffer 40, outputBitstream 48, completionEvent 56, bufferFmt 64, pictureStruct 68, pictureType 72, codecPicParams 80, meHintCountsPerBlock 1632, meExternalHints 1664, qpDeltaMap 1712, alphaBuffer 1736, meExternalSbHints 1744, outputReconBuffer 1760, reserved3 1768, reserved4 2904 }
    NV_ENC_LOCK_BITSTREAM 1552 8 { version 0, flags 4, outputBitstream 8, sliceOffsets 16, frameIdx 24, hwEncodeStatus 28, numSlices 32, bitstreamSizeInBytes 36, outputTimeStamp 40, outputDuration 48, bitstreamBufferPtr 56, pictureType 64, pictureStruct 68, frameAvgQP 72, frameSatd 76, ltrFrameIdx 80, ltrFrameBitmap 84, temporalId 88, outputStatsPtrSize 112, outputStatsPtr 120, frameIdxDisplay 128, reserved1 132, reserved2 1016, reservedInternal 1520 }
    NV_ENC_MAP_INPUT_RESOURCE 1544 8 { version 0, subResourceIndex 4, inputResource 8, registeredResource 16, mappedResource 24, mappedBufferFmt 32, reserved1 36, reserved2 1040 }
    NV_ENC_REGISTER_RESOURCE 1536 8 { version 0, resourceType 4, width 8, height 12, pitch 16, subResourceIndex 20, resourceToRegister 24, registeredResource 32, bufferFormat 40, bufferUsage 44, pInputFencePoint 48, chromaOffset 56, reserved1 64, reserved2 1048 }
    NV_ENC_SEQUENCE_PARAM_PAYLOAD 1544 8 { version 0, inBufferSize 4, spsId 8, ppsId 12, spsppsBuffer 16, outSPSPPSPayloadSize 24, reserved 32, reserved2 1032 }
    NV_ENC_EVENT_PARAMS 1544 8 { version 0, completionEvent 8, reserved1 16, reserved2 1032 }
    NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS 1552 8 { version 0, deviceType 4, device 8, reserved 16, apiVersion 24, reserved1 28, reserved2 1040 }
    NV_ENCODE_API_FUNCTION_LIST 2552 8 { version 0, nvEncOpenEncodeSession 8, nvEncGetEncodeGUIDCount 16, nvEncGetEncodeGUIDs 40, nvEncGetEncodeCaps 64, nvEncGetEncodePresetGUIDs 80, nvEncInitializeEncoder 96, nvEncCreateBitstreamBuffer 120, nvEncDestroyBitstreamBuffer 128, nvEncEncodePicture 136, nvEncLockBitstream 144, nvEncUnlockBitstream 152, nvEncGetSequenceParams 184, nvEncRegisterAsyncEvent 192, nvEncUnregisterAsyncEvent 200, nvEncMapInputResource 208, nvEncUnmapInputResource 216, nvEncDestroyEncoder 224, nvEncOpenEncodeSessionEx 240, nvEncRegisterResource 248, nvEncUnregisterResource 256, nvEncReconfigureEncoder 264, nvEncGetLastErrorString 304, nvEncGetEncodePresetConfigEx 320, nvEncLookaheadPicture 344, reserved2 352 }
}
const _: () = {
    assert!(NV_ENC_CAPS_PARAM_VER == 0x7101000c);
    assert!(NV_ENC_CREATE_BITSTREAM_BUFFER_VER == 0x7101000c);
    assert!(NV_ENC_RC_PARAMS_VER == 0x7101000c);
    assert!(NV_ENC_CONFIG_VER == 0xf108000c);
    assert!(NV_ENC_INITIALIZE_PARAMS_VER == 0xf106000c);
    assert!(NV_ENC_RECONFIGURE_PARAMS_VER == 0xf101000c);
    assert!(NV_ENC_PRESET_CONFIG_VER == 0xf104000c);
    assert!(NV_ENC_PIC_PARAMS_VER == 0xf106000c);
    assert!(NV_ENC_LOCK_BITSTREAM_VER == 0xf101000c);
    assert!(NV_ENC_MAP_INPUT_RESOURCE_VER == 0x7104000c);
    assert!(NV_ENC_REGISTER_RESOURCE_VER == 0x7104000c);
    assert!(NV_ENC_SEQUENCE_PARAM_PAYLOAD_VER == 0x7101000c);
    assert!(NV_ENC_EVENT_PARAMS_VER == 0x7101000c);
    assert!(NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER == 0x7101000c);
    assert!(NV_ENCODE_API_FUNCTION_LIST_VER == 0x7102000c && NVENCAPI_VERSION == 0x0100000c);
};
