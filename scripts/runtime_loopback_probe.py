def add_peer_options(parser):
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--peer-group", dest="peer_group", action="store_const", const="predeclared",
                       help="create the first dedicated sidecar before the owner starts")
    group.add_argument("--live-peer", dest="peer_group", action="store_const", const="live",
                       help="create the first dedicated sidecar after the owner starts")


def start_loopback_probe(run, peer_group, backend, network):
    flags = ["--label", "io.codeyard.runtime=" + backend, "--network", network]
    command = ["alpine", "sleep", "180"]
    if not peer_group:
        return run("docker", "run", "-d", *flags, *command), None
    if peer_group == "live":
        owner = run("docker", "run", "-d", *flags, *command)
        sidecar = run("docker", "run", "-d", "--network", "container:" + owner, *command)
        return sidecar, owner
    owner = run("docker", "create", *flags, *command)
    sidecar = run("docker", "create", "--network", "container:" + owner, *command)
    run("docker", "start", owner, sidecar)
    return sidecar, owner
