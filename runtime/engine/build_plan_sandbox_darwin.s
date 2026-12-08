// Link the system sandbox API in the CGO-disabled runtime bundle.
#include "textflag.h"

TEXT sandboxInitTrampoline<>(SB),NOSPLIT,$0-0
	JMP planner_sandbox_init(SB)
GLOBL ·sandboxInitAddress(SB),RODATA,$8
DATA ·sandboxInitAddress(SB)/8,$sandboxInitTrampoline<>(SB)
