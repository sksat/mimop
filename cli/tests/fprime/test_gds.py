"""Run by cli/tests/fprime.rs through the GDS's own pytest integration API."""


def command(api, name, args, events):
    api.clear_histories()
    api.send_command(name, args)
    opcode = api.translate_command_name(name)
    events = [
        *events,
        api.get_event_pred("CdhCore.cmdDisp.OpCodeDispatched", [opcode, None]),
        api.get_event_pred("CdhCore.cmdDisp.OpCodeCompleted", [opcode]),
    ]
    for event in events:
        assert api.await_event(event, start=0, timeout=30)


def test_round_trip(fprime_test_api):
    api = fprime_test_api
    # The GDS processes lose what they send each other until all are connected.
    # That includes the version events of the start, so ask for them again.
    assert api.await_telemetry("ComFprime.comQueue.comQueueDepth", start=0, timeout=60)

    versions = [f"CdhCore.version.{name}" for name in ("FrameworkVersion", "ProjectVersion", "LibraryVersions")]
    command(api, "CdhCore.version.VERSION", ["ALL"], versions)
    command(api, "CdhCore.cmdDisp.CMD_NO_OP", [], ["CdhCore.cmdDisp.NoOpReceived"])
    received = api.get_event_pred("CdhCore.cmdDisp.NoOpStringReceived", ["essiun"])
    command(api, "CdhCore.cmdDisp.CMD_NO_OP_STRING", ["essiun"], [received])
    assert api.await_telemetry("CdhCore.cmdDisp.CommandsDispatched", 3, start=0, timeout=30)
