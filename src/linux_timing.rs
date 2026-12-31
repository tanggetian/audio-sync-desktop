//! Linux 定时与线程优先级辅助：音频播放与 UDP 线程尽量申请实时调度（SCHED_RR）或提高 nice 优先级，
//! 失败时静默降级为普通调度，不阻塞启动。

use std::ffi::c_int;

const SCHED_RR: c_int = 2;
const PRIO_PROCESS: c_int = 0;

#[repr(C)]
struct SchedParam {
    sched_priority: c_int,
}

extern "C" {
    fn sched_setscheduler(pid: c_int, policy: c_int, param: *const SchedParam) -> c_int;
    fn setpriority(which: c_int, who: u32, prio: c_int) -> c_int;
}

/// 将当前线程设为最高实时优先级（用于音频播放与本机延迟监听线程）。
pub fn set_current_thread_time_critical() {
    unsafe {
        let param = SchedParam { sched_priority: 10 };
        if sched_setscheduler(0, SCHED_RR, &param) < 0 {
            let _ = setpriority(PRIO_PROCESS, 0, -10);
        }
    }
}

/// 将当前线程设为高优先级（用于 UDP 收发线程）。
pub fn set_current_thread_highest() {
    unsafe {
        let param = SchedParam { sched_priority: 5 };
        if sched_setscheduler(0, SCHED_RR, &param) < 0 {
            let _ = setpriority(PRIO_PROCESS, 0, -5);
        }
    }
}
