//! xTool V2 TLS-WebSocket network protocol (X1, P2, P2S, P3, F1, F1 Ultra, F2 Ultra, F2 Ultra UV).
//!
//! Portions adapted from MIT-licensed PiLight (`crates/xtool/src/v2.rs` and
//! `src-tauri/src/session/xtool_v2/*.rs`, commit `1aed62f`).
//! Copyright (c) 2026 PiLight Developers.

pub mod camera;
pub mod framing;
pub mod mock;
pub mod transport;
pub mod types;

pub use camera::{
    GS_FIELD_PPM, P2S_FIELD_MM, P2S_FIELD_PPM, P2S_GRID_PITCH_MM, turn_half, warp_grid,
    warp_grid_rect, warp_gs_field, warp_p2s_overview,
};
pub use framing::{
    BEAT, BEAT_ANSWER, FILE_DATA_OP, FILE_REQ_OP, FrameError, HEADER_LEN, MAX_BODY_LEN, T_BEAT,
    T_FILE, T_JSON, V2_PORT, crc16_arc, encode_file_data_reply, encode_file_offset,
    encode_file_request, frame, is_file_frame_type, md5_hex, md5_of_reader, parse_file_data_header,
    parse_file_request, parse_frame, parse_frame_verified, try_frame, verify_frame_crc,
};
pub use mock::{VirtualPairingMode, VirtualXToolV2, VirtualXToolV2Config, VirtualXToolV2Model};
pub use transport::{ReadSeek, V2Client};
pub use types::{
    F2_ULTRA_DEFAULT_BED_Z_MM, GsEventTranslator, P3_APPROACH_MARGIN, P3_BED_FOCUS_V,
    P3_FOCUS_DISTANCE, P3_MOST_BELOW, V2CameraKind, V2CameraSnapshot, V2DeviceEvent, V2DeviceState,
    V2Dialect, V2Error, V2FileSocketMode, V2FrameTarget, V2GsCameraGrid, V2MachineInfo,
    V2MeasureRequest, V2MeasureResult, V2P2sGrid, V2PairedCredentials, V2ProcessAction,
    V2StopOptions, V2StopReport, V2UploadTarget, V2WorkMode, X1_BED_BELOW_FOCUS,
    X1_DEFAULT_BED_FOCUS_V, bed_focus_from_calibration, generate_task_id, material_height,
    p3_focus_lift, p3_height_for_lift, parse_gs_camera_grid, parse_p2s_grid, parse_x1_events,
};
