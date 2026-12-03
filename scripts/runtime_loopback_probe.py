def start_loopback_probe(run, peer_group, backend, network):
    flags = ["--label", "io.codeyard.runtime=" + backend, "--network", network]
    command = ["alpine", "sleep", "180"]
    if not peer_group:
        return run("docker", "run", "-d", *flags, *command), None
    owner = run("docker", "create", *flags, *command)
    sidecar = run("docker", "create", "--network", "container:" + owner, *command)
    run("docker", "start", owner, sidecar)
    return sidecar, owner
