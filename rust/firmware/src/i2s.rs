//! PCM1808 capture over I2S, using the ESP-IDF channel API directly.
//!
//! esp-idf-hal's `I2sDriver` routes the receive-overflow event into the same notifier as
//! normal receives, so it cannot count dropped DMA buffers. This module registers its own
//! overflow callback instead; the count is the "Audio gaps" figure on the web page.

use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

use esp_idf_svc::sys::*;

/// DMA buffers lost because the sampler did not read in time.
pub static GAPS: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn on_overflow(_: i2s_chan_handle_t, _: *mut i2s_event_data_t, _: *mut c_void) -> bool {
    GAPS.fetch_add(1, Ordering::Relaxed);
    false
}

pub struct Pins {
    pub mclk: i32,
    pub bclk: i32,
    pub ws: i32,
    pub din: i32,
}

/// A running receive channel: 32-bit stereo Philips I2S, controller (master) mode,
/// MCLK = 256 x fs.
pub struct Rx(i2s_chan_handle_t);

// The handle is only used from the thread that owns this value.
unsafe impl Send for Rx {}

impl Rx {
    pub fn start(fs: u32, pins: Pins) -> Result<Self, EspError> {
        let cc = i2s_chan_config_t {
            id: i2s_port_t_I2S_NUM_0,
            role: i2s_role_t_I2S_ROLE_MASTER,
            dma_desc_num: 10,
            dma_frame_num: 480, // 10 x 5 ms of buffering
            ..Default::default()
        };
        let mut h: i2s_chan_handle_t = ptr::null_mut();
        esp!(unsafe { i2s_new_channel(&cc, ptr::null_mut(), &mut h) })?;
        let rx = Rx(h);

        let sc = i2s_std_config_t {
            clk_cfg: i2s_std_clk_config_t {
                sample_rate_hz: fs,
                clk_src: soc_periph_i2s_clk_src_t_I2S_CLK_SRC_DEFAULT,
                mclk_multiple: i2s_mclk_multiple_t_I2S_MCLK_MULTIPLE_256,
                ..Default::default()
            },
            // Same as IDF's I2S_STD_PHILIPS_SLOT_DEFAULT_CONFIG(32BIT, STEREO) on the S3.
            slot_cfg: i2s_std_slot_config_t {
                data_bit_width: i2s_data_bit_width_t_I2S_DATA_BIT_WIDTH_32BIT,
                slot_bit_width: i2s_slot_bit_width_t_I2S_SLOT_BIT_WIDTH_AUTO,
                slot_mode: i2s_slot_mode_t_I2S_SLOT_MODE_STEREO,
                slot_mask: i2s_std_slot_mask_t_I2S_STD_SLOT_BOTH,
                ws_width: 32,
                ws_pol: false,
                bit_shift: true,
                left_align: true,
                big_endian: false,
                bit_order_lsb: false,
            },
            gpio_cfg: i2s_std_gpio_config_t {
                mclk: pins.mclk,
                bclk: pins.bclk,
                ws: pins.ws,
                dout: -1,
                din: pins.din,
                invert_flags: Default::default(),
            },
        };
        esp!(unsafe { i2s_channel_init_std_mode(rx.0, &sc) })?;

        let cb = i2s_event_callbacks_t { on_recv_q_ovf: Some(on_overflow), ..Default::default() };
        esp!(unsafe { i2s_channel_register_event_callback(rx.0, &cb, ptr::null_mut()) })?;
        esp!(unsafe { i2s_channel_enable(rx.0) })?;
        Ok(rx)
    }

    /// Reads interleaved L/R samples into `buf`; returns the number of samples read.
    pub fn read(&mut self, buf: &mut [i32], timeout_ms: u32) -> Result<usize, EspError> {
        let mut got = 0usize;
        esp!(unsafe {
            i2s_channel_read(self.0, buf.as_mut_ptr().cast(), core::mem::size_of_val(buf), &mut got, timeout_ms)
        })?;
        Ok(got / 4)
    }
}

impl Drop for Rx {
    fn drop(&mut self) {
        unsafe {
            i2s_channel_disable(self.0);
            i2s_del_channel(self.0);
        }
    }
}
