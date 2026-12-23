//! Ruida controller protocol support.
//!
//! The implementation separates offline native-job compilation, controller
//! storage transfer, and live execution. The storage client can upload and
//! verify uniquely named files but deliberately exposes no start command.

pub mod adapter;
pub mod compiler;
pub mod protocol;
pub mod runtime;
pub mod target;
pub mod transport;
pub mod virtual_controller;

pub use adapter::{RuidaAdapterDescriptor, RuidaEthernetAdapter, RuidaUsbAdapter};
pub use compiler::{
    RuidaCompilationConfig, RuidaCompilationError, RuidaCompiledJob, RuidaCoordinateTransform,
    RuidaLayerSummary, RuidaPowerOverride, RuidaReferencePoint, compile_ruida_job,
    compile_ruida_storage_sentinel,
};
pub use protocol::{
    ACK, DEFAULT_MAGIC, ENQ, ERR, KNOWN_MACHINE_STATUS_BITS, MACHINE_STATUS_JOB_RUNNING,
    MACHINE_STATUS_MOVING, MACHINE_STATUS_PART_END, MAX_CONTROLLER_FILENAME_BYTES,
    MAX_CONTROLLER_FILES, MAX_UDP_DATAGRAM_SIZE, MAX_UDP_PAYLOAD_SIZE, MEMORY_FILE_COUNT,
    MEMORY_MAINBOARD_VERSION, NAK, RDC6442S_CARD_ID, RUIDA_UDP_PORT, RuidaCodec, RuidaJogAxis,
    RuidaManualMotionCommand, RuidaMemoryReply, RuidaProcessAction, RuidaProtocolError,
    controller_file_transfer_command, decode_i14, decode_i32, decode_power_percent, decode_u14,
    decode_u35, delete_document_command, document_name_command, document_name_reply, encode_i14,
    encode_i32, encode_power_percent, encode_speed_mm_s, encode_u14, encode_u35, enquiry_command,
    file_transfer_command, home_xy_command, is_ephemeral_upload_filename, jog_speed_command,
    memory_read_command, memory_reply, normalize_controller_filename, normalize_upload_filename,
    parse_delete_document_command, parse_document_name_reply, parse_file_transfer_command,
    parse_manual_motion_command, parse_memory_reply, parse_memory_text_reply,
    parse_process_control_command, parse_select_document_command, process_control_command,
    relative_jog_command, select_document_command,
};
pub use runtime::{
    RuidaRecoveryReason, RuidaRuntime, RuidaRuntimeConfig, RuidaRuntimeError, RuidaRuntimePhase,
    RuidaRuntimeSnapshot,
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
    RuidaVirtualIo, RuidaVirtualUsbPort, SerialRuidaUsbPort, ValidatedRdFile,
    validate_swizzled_rd_file,
};
pub use virtual_controller::{
    RuidaVirtualController, RuidaVirtualExecutionState, RuidaVirtualFile, RuidaVirtualResponse,
};
