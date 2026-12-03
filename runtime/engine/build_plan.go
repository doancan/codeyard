package main

import (
	"bytes"
	"fmt"
	"strings"

	"github.com/moby/buildkit/frontend/dockerfile/instructions"
	"github.com/moby/buildkit/frontend/dockerfile/parser"
	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

type nativePlanInput struct {
	Data             []byte
	Platform, Target string
	Args             map[string]string
	Remaining        int64
}

type nativePlan struct {
	commands       map[*parser.Node]instructions.Command
	Stages         []nativeStage
	GlobalEnv, Log []string
	Wanted         string
	Escape         rune
	Remaining      int64
}

func (plan *nativePlan) resolve(input nativePlanInput, lookup func(int, string) ([]string, error)) error {
	requireBuildKit := func(reason string) error { return &buildKitFallback{reason: reason} }
	if _, _, _, custom := parser.DetectSyntax(input.Data); custom {
		return requireBuildKit("custom Dockerfile frontend")
	}
	tree, err := parser.Parse(bytes.NewReader(input.Data))
	if err != nil {
		return err
	}
	nodes := tree.AST.Children
	instructionCount := len(nodes)
	// Count the entire Dockerfile before expanding ARGs or selecting a target.
	const maxInstructions = 100_000
	if instructionCount > maxInstructions {
		return fmt.Errorf("Dockerfile has %d instructions; maximum is %d", len(nodes), maxInstructions)
	}
	const maxStages = 10_000
	stages := 0
	for _, node := range nodes {
		if strings.EqualFold(node.Value, "FROM") {
			stages++
			if stages > maxStages {
				return fmt.Errorf("line %d: Dockerfile exceeds the maximum of %d stages", node.StartLine, maxStages)
			}
		}
	}
	wanted, err := normalPlatform(input.Platform)
	if err != nil {
		return err
	}
	globalEnv := nativePlatformArgs(wanted, input.Target, input.Args)
	if err := checkNativeEnvironment(globalEnv); err != nil {
		return err
	}
	lex := nativeExpansion(tree.EscapeToken, &input.Remaining)
	for len(nodes) > 0 && strings.EqualFold(nodes[0].Value, "ARG") {
		plan.Log = append(plan.Log, fmt.Sprintf("line %d: %s", nodes[0].StartLine, nodes[0].Original))
		cmd, err := instructions.ParseCommand(nodes[0])
		if err != nil {
			return err
		}
		globalEnv, err = buildArgEnv(cmd.(*instructions.ArgCommand), globalEnv, input.Args, nil, lex)
		if err != nil {
			return err
		}
		nodes = nodes[1:]
	}
	globals := shell.EnvsFromSlice(globalEnv)
	graph, err := nativeBuildStages(nodes, input.Target, globals, lex)
	if err != nil {
		return err
	}
	chain, err := graph.schedule(globals, lex, nil)
	if err != nil {
		return err
	}

	// Check the entire reachable graph before a RUN can change anything.

	plan.commands = make(map[*parser.Node]instructions.Command)
	imageLookups := 0
	prepare := func(stage nativeStage, node *parser.Node) error {
		reason := func(detail string) error { return requireBuildKit(fmt.Sprintf("line %d: %s", node.StartLine, detail)) }
		switch strings.ToUpper(node.Value) {
		case "RUN", "COPY", "ARG", "CMD", "ENTRYPOINT", "ENV", "EXPOSE", "HEALTHCHECK", "LABEL", "ONBUILD", "STOPSIGNAL", "USER":
		default:
			return reason(node.Value)
		}
		if len(node.Heredocs) > 0 {
			return reason("heredoc")
		}
		command, err := instructions.ParseCommand(node)
		if err != nil {
			return err
		}
		switch c := command.(type) {
		case *instructions.RunCommand:
			if len(c.CmdLine) == 0 {
				return fmt.Errorf("line %d: missing command", node.StartLine)
			}
			if detail := unsupportedRunOption(c); detail != "" {
				return reason(detail)
			}
		case *instructions.CopyCommand:
			if _, internal := stage.sources[c.From]; c.From != "" && !internal {
				imageLookups++
			}
			if unsupportedCopyOptions(c) {
				return reason("COPY options")
			}
		}
		plan.commands[node] = command
		return nil
	}
	const maxImageLookups = 512
	validate := func(chain []nativeStage) error {
		imageLookups = 0
		for _, stage := range chain {
			if stage.parent < 0 && stage.base != "scratch" {
				imageLookups++
			}
			for _, node := range stage.nodes {
				if err := prepare(stage, node); err != nil {
					return err
				}
			}
		}

		if imageLookups > maxImageLookups {
			return fmt.Errorf("native build requires %d image lookups; maximum is %d", imageLookups, maxImageLookups)
		}
		return nil
	}
	if err := validate(chain); err != nil {
		return err
	}

	lookups := 0
	declared := make(map[int][]string)
	var addsDependency bool
	resolveTriggers := func(stage nativeStage) ([]*parser.Node, error) {
		var triggers []string
		if stage.parent >= 0 {
			var cached bool
			triggers, cached = declared[stage.parent]
			if !cached {
				for _, node := range graph.stages[stage.parent].nodes {
					if strings.EqualFold(node.Value, "ONBUILD") {
						cmd, err := instructions.ParseCommand(node)
						if err != nil {
							return nil, err
						}
						triggers = append(triggers, cmd.(*instructions.OnbuildCommand).Expression)
					}
				}
				declared[stage.parent] = triggers
			}
		} else if stage.base != "scratch" {
			if lookups >= maxImageLookups {
				return nil, fmt.Errorf("native build exceeds %d image lookups", maxImageLookups)
			}
			lookups++
			var err error
			triggers, err = lookup(stage.id, stage.base)
			if err != nil {
				return nil, fmt.Errorf("line %d: resolve local FROM %q: %w", stage.from.StartLine, stage.base, err)
			}
		}
		instructionCount += len(triggers)
		if instructionCount > maxInstructions {
			return nil, fmt.Errorf("Dockerfile has %d instructions including ONBUILD triggers; maximum is %d", instructionCount, maxInstructions)
		}
		var inherited []*parser.Node
		for _, trigger := range triggers {
			parsed, err := parser.Parse(strings.NewReader(trigger))
			if err != nil {
				return nil, fmt.Errorf("parse ONBUILD trigger: %w", err)
			}
			if len(parsed.AST.Children) != 1 {
				return nil, fmt.Errorf("ONBUILD trigger must contain one instruction")
			}
			node := parsed.AST.Children[0]
			node.StartLine = stage.from.StartLine
			if strings.EqualFold(node.Value, "ONBUILD") {
				return nil, fmt.Errorf("nested ONBUILD trigger")
			}
			if strings.EqualFold(node.Value, "COPY") {
				cmd, err := instructions.ParseCommand(node)
				if err != nil {
					return nil, err
				}
				if cmd.(*instructions.CopyCommand).From != "" {
					addsDependency = true
				}
			}
			inherited = append(inherited, node)
		}
		return inherited, nil
	}
	// Resolve a whole reachable set per round so parallel branches and stages
	// already reachable through ordinary COPY do not consume extra rounds.
	const maxOnbuildRounds = 16
	resolved := make(map[int][]*parser.Node)
	for round := 0; ; round++ {
		addsDependency = false
		for i, stage := range chain {
			if _, ok := resolved[stage.id]; ok {
				continue
			}
			triggers, err := resolveTriggers(stage)
			if err != nil {
				return err
			}
			resolved[stage.id] = triggers
			if len(triggers) > 0 {
				chain[i].nodes = append(triggers, stage.nodes...)
			}
		}
		if !addsDependency {
			break
		}
		if round == maxOnbuildRounds {
			return fmt.Errorf("ONBUILD triggers keep adding dependencies: more than %d rounds", maxOnbuildRounds)
		}
		chain, err = graph.schedule(globals, lex, resolved)
		if err != nil {
			return err
		}
	}
	if err := validate(chain); err != nil {
		return err
	}

	plan.Stages = chain
	plan.GlobalEnv = globalEnv
	plan.Wanted = wanted
	plan.Escape = tree.EscapeToken
	plan.Remaining = input.Remaining
	return nil
}
