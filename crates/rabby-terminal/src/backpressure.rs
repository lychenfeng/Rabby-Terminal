use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Backpressure controller for high-speed output
///
/// This module implements flow control to prevent UI freeze during
/// high-speed output (e.g., `yes`, `cat` large files).
pub struct BackpressureController {
    state: Arc<Mutex<BackpressureState>>,
    condvar: Arc<Condvar>,
    max_queue_size: usize,
    high_watermark: usize,
    low_watermark: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackpressureState {
    /// Normal operation - accept all data
    Normal,
    /// High pressure - slow down producer
    HighPressure,
    /// Critical pressure - pause producer
    Paused,
}

impl BackpressureController {
    /// Create a new backpressure controller
    ///
    /// # Arguments
    /// * `max_queue_size` - Maximum number of items in queue
    /// * `high_watermark` - Threshold to enter high pressure (0.0-1.0)
    /// * `low_watermark` - Threshold to exit high pressure (0.0-1.0)
    pub fn new(max_queue_size: usize, high_watermark: f32, low_watermark: f32) -> Self {
        let high_watermark = (max_queue_size as f32 * high_watermark) as usize;
        let low_watermark = (max_queue_size as f32 * low_watermark) as usize;

        Self {
            state: Arc::new(Mutex::new(BackpressureState::Normal)),
            condvar: Arc::new(Condvar::new()),
            max_queue_size,
            high_watermark,
            low_watermark,
        }
    }

    /// Check if we can accept more data
    ///
    /// Returns true if data can be accepted, false if we should wait
    pub fn can_accept(&self, queue_size: usize) -> bool {
        let state = self.state.lock().unwrap();
        match *state {
            BackpressureState::Normal => true,
            BackpressureState::HighPressure => queue_size < self.max_queue_size,
            BackpressureState::Paused => false,
        }
    }

    /// Update backpressure state based on queue size
    ///
    /// Call this after producing or consuming data
    pub fn update(&self, queue_size: usize) {
        let mut state = self.state.lock().unwrap();

        let new_state = if queue_size >= self.max_queue_size {
            BackpressureState::Paused
        } else if queue_size >= self.high_watermark {
            BackpressureState::HighPressure
        } else if queue_size <= self.low_watermark {
            BackpressureState::Normal
        } else {
            // Stay in current state (hysteresis)
            match *state {
                BackpressureState::Normal => BackpressureState::Normal,
                BackpressureState::HighPressure => BackpressureState::HighPressure,
                BackpressureState::Paused => {
                    if queue_size < self.max_queue_size {
                        BackpressureState::HighPressure
                    } else {
                        BackpressureState::Paused
                    }
                }
            }
        };

        *state = new_state;

        // Notify waiting threads when state changes to allow more data
        if new_state != BackpressureState::Paused {
            self.condvar.notify_all();
        }
    }

    /// Wait until we can accept more data
    ///
    /// Returns true if we can proceed, false if timeout occurred
    pub fn wait_for_capacity(&self, _queue_size: usize, timeout: Duration) -> bool {
        let start = Instant::now();
        let mut state = self.state.lock().unwrap();

        while *state == BackpressureState::Paused {
            let elapsed = start.elapsed();
            if elapsed >= timeout {
                return false;
            }

            let remaining = timeout - elapsed;
            let (new_state, _wait_timeout_result) =
                self.condvar.wait_timeout(state, remaining).unwrap();
            state = new_state;
        }

        true
    }

    /// Get current state
    pub fn state(&self) -> BackpressureState {
        *self.state.lock().unwrap()
    }

    /// Reset to normal state
    pub fn reset(&self) {
        let mut state = self.state.lock().unwrap();
        *state = BackpressureState::Normal;
        self.condvar.notify_all();
    }
}

impl Default for BackpressureController {
    fn default() -> Self {
        Self::new(1000, 0.8, 0.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn test_backpressure_creation() {
        let controller = BackpressureController::new(100, 0.8, 0.2);
        assert_eq!(controller.state(), BackpressureState::Normal);
    }

    #[test]
    fn test_can_accept() {
        let controller = BackpressureController::new(100, 0.8, 0.2);

        // Normal state - can accept
        assert!(controller.can_accept(0));
        assert!(controller.can_accept(50));

        // High pressure - can accept up to max
        controller.update(85);
        assert!(controller.can_accept(90));

        // Paused - cannot accept
        controller.update(100);
        assert!(!controller.can_accept(100));
    }

    #[test]
    fn test_state_transitions() {
        let controller = BackpressureController::new(100, 0.8, 0.2);

        // Normal -> High pressure
        controller.update(85);
        assert_eq!(controller.state(), BackpressureState::HighPressure);

        // High pressure -> Paused
        controller.update(100);
        assert_eq!(controller.state(), BackpressureState::Paused);

        // Paused -> High pressure (when queue drops)
        controller.update(90);
        assert_eq!(controller.state(), BackpressureState::HighPressure);

        // High pressure -> Normal (when queue drops below low watermark)
        controller.update(15);
        assert_eq!(controller.state(), BackpressureState::Normal);
    }

    #[test]
    fn test_wait_for_capacity() {
        let controller = Arc::new(BackpressureController::new(10, 0.8, 0.2));
        let controller_clone = controller.clone();

        // Fill to capacity
        controller.update(10);

        // Spawn a thread that will resume after a delay
        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            controller_clone.update(5);
        });

        // Wait should succeed after resume
        let result = controller.wait_for_capacity(10, Duration::from_millis(200));
        assert!(result);

        handle.join().unwrap();
    }

    #[test]
    fn test_wait_timeout() {
        let controller = BackpressureController::new(10, 0.8, 0.2);

        // Fill to capacity
        controller.update(10);

        // Wait should timeout
        let result = controller.wait_for_capacity(10, Duration::from_millis(50));
        assert!(!result);
    }

    #[test]
    fn test_reset() {
        let controller = BackpressureController::new(10, 0.8, 0.2);

        controller.update(10);
        assert_eq!(controller.state(), BackpressureState::Paused);

        controller.reset();
        assert_eq!(controller.state(), BackpressureState::Normal);
    }
}
