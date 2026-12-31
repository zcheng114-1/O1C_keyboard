//! Background HID service. Only this module touches the device.

pub mod hid;

pub use hid::{
    DeviceService, MediaAssetInfo, MediaCatalog, MediaUploadResult, ServiceEvent, StatsSnapshot,
};
