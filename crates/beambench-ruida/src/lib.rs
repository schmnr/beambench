//! Ruida controller protocol support.
//!
//! The implementation separates offline native-job compilation, controller
//! storage transfer, and live execution. The storage client can upload and
//! verify uniquely named files but deliberately exposes no start command.

pub mod adapter;
pub mod compiler;
pub mod protocol;
pub mod runtime;
pub mod settings;
pub mod target;
pub mod transport;
pub mod virtual_controller;

pub use adapter::{RuidaAdapterDescriptor, RuidaEthernetAdapter, RuidaUsbAdapter};
pub use compiler::{
    RuidaCompilationConfig, RuidaCompilationError, RuidaCompiledJob, RuidaCoordinateTransform,
    RuidaLayerSummary, RuidaPowerOverride, RuidaReferencePoint, RuidaTube, RuidaTubePower,
    RuidaTubeSetting, compile_ruida_job, compile_ruida_storage_sentinel,
};
pub use protocol::{
    ACK, DEFAULT_MAGIC, ENQ, ERR, KNOWN_MACHINE_STATUS_BITS, KNOWN_RUIDA_MAGIC_KEYS,
    MACHINE_STATUS_JOB_RUNNING, MACHINE_STATUS_MOVING, MACHINE_STATUS_PART_END,
    MAX_CONTROLLER_FILENAME_BYTES, MAX_CONTROLLER_FILES, MAX_UDP_DATAGRAM_SIZE,
    MAX_UDP_PAYLOAD_SIZE, MEMORY_FILE_COUNT, MEMORY_MAINBOARD_VERSION, MEMORY_POSITION_U,
    MEMORY_POSITION_X, MEMORY_POSITION_Y, MEMORY_POSITION_Z, MEMORY_ROTATE_DIAMETER,
    MEMORY_ROTATE_PULSE, MEMORY_SYSTEM_SETTINGS, MEMORY_U_AXIS_CONTROL, NAK, RDC6442S_CARD_ID,
    ROTARY_WRITABLE_MEMORY_ADDRESSES, RUIDA_UDP_PORT, RuidaCodec, RuidaJogAxis,
    RuidaManualMotionCommand, RuidaMemoryReply, RuidaPositionMicrometres, RuidaProcessAction,
    RuidaProtocolError, RuidaRotaryAxisChannel, RuidaRotaryReadback, RuidaRotarySettings,
    SYSTEM_SETTINGS_ROTARY_ENABLE_BIT, U_AXIS_CONTROL_ENABLE_BIT, absolute_move_command,
    controller_file_transfer_command, decode_i14, decode_i32, decode_power_percent, decode_u14,
    decode_u35, delete_document_command, document_name_command, document_name_reply, encode_i14,
    encode_i32, encode_i32_as_u35, encode_power_percent, encode_speed_mm_s, encode_u14, encode_u35,
    enquiry_command, file_transfer_command, home_xy_command, is_ephemeral_upload_filename,
    is_rotary_writable_address, is_valid_ruida_magic_key, jog_speed_command, memory_read_command,
    memory_reply, memory_write_command, normalize_controller_filename, normalize_upload_filename,
    parse_delete_document_command, parse_document_name_reply, parse_file_transfer_command,
    parse_manual_motion_command, parse_memory_reply, parse_memory_text_reply,
    parse_memory_write_command, parse_process_control_command, parse_select_document_command,
    process_control_command, relative_jog_command, select_document_command,
};
pub use runtime::{
    RuidaRecoveryReason, RuidaRuntime, RuidaRuntimeConfig, RuidaRuntimeError, RuidaRuntimePhase,
    RuidaRuntimeSnapshot,
};
pub use settings::{
    AXIS_CONTROL_AUTO_HOME, AXIS_CONTROL_DIR_POLARITY, AXIS_CONTROL_KEYPAD_POLARITY,
    AXIS_CONTROL_LIMIT_POLARITY, MEMORY_HOME_SPEED, MEMORY_IDLE_ACCEL, MEMORY_IDLE_SPEED,
    MEMORY_LASER1_MAX_POWER, MEMORY_LASER1_MIN_POWER, MEMORY_START_SPEED,
    MEMORY_SYSTEM_CONTROL_MODE, MEMORY_X_AXIS_CONTROL, MEMORY_X_MAX_TRAVEL, MEMORY_X_STEP_LENGTH,
    MEMORY_Y_AXIS_CONTROL, MEMORY_Y_MAX_TRAVEL, MEMORY_Y_STEP_LENGTH,
    RETURN_POSITION_ABSOLUTE_ORIGIN, RETURN_POSITION_MASK, RETURN_POSITION_NONE,
    RETURN_POSITION_ORIGIN, RUIDA_SETTING_ALLOWLIST, RuidaCalibrationAxis, RuidaSettingGroup,
    RuidaSettingSpec, RuidaSettingValue, RuidaSettingValueKind, RuidaSettingsError,
    default_virtual_settings, find_ruida_setting, validate_ruida_setting_write,
};
pub use target::{
    KNOWN_RUIDA_TARGETS, RDC6442S_ETHERNET_TARGET, RDC6442S_USB_TARGET,
    RUIDA_TRANSPORT_ETHERNET_UDP, RUIDA_TRANSPORT_USB_SERIAL, RuidaCompatibilityTarget,
    target_for_card_id, target_for_probe, target_for_usb_probe,
};
pub use transport::{
    RUIDA_UDP_REPLY_PORT, RUIDA_USB_BAUD_RATE, RUIDA_USB_DEFAULT_WRITE_TIMEOUT, RUIDA_USB_PID,
    RUIDA_USB_VID, RUIDA_USB_WINDOWS_DRIVER_GUIDANCE, RUIDA_USB_WRITE_CHUNK_BYTES, RuidaDatagramIo,
    RuidaIdentityProbe, RuidaProbeClassification, RuidaReplyExpectation, RuidaStorageClient,
    RuidaStoredFile, RuidaTransferConfig, RuidaTransferError, RuidaTransport, RuidaUdpIo,
    RuidaUploadPhase, RuidaUploadProgress, RuidaUploadReceipt, RuidaUsbPort, RuidaUsbTransport,
    RuidaVirtualFault, RuidaVirtualIo, RuidaVirtualUsbPort, SerialRuidaUsbPort, ValidatedRdFile,
    validate_swizzled_rd_file,
};
pub use virtual_controller::{
    RuidaVirtualController, RuidaVirtualExecutionState, RuidaVirtualFile, RuidaVirtualResponse,
};
