package moe.svr.psvrp.headset

import moe.svr.psvrp.headset.protocol.Gaze
import moe.svr.psvrp.headset.protocol.Pose

internal fun StreamActivity.createFocusSweep(): ((Pose) -> Gaze?)? = null
