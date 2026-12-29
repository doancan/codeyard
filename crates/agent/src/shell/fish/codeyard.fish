# Codeyard shell integration (fish): loaded from vendor_conf.d.
if status is-interactive; and test "$TERM_PROGRAM" = codeyard; and not set -q __cy_loaded
    set -g __cy_loaded 1
    # A terminal on a server: the folder of the `codeyard` command comes first again at the first prompt, when config.fish has
    # made what it wants of PATH.
    if set -q CODEYARD_REMOTE_BIN
        function __cy_path --on-event fish_prompt
            functions -e __cy_path
            set -l rest
            for folder in $PATH
                test "$folder" = "$CODEYARD_REMOTE_BIN"; or set -a rest $folder
            end
            set -gx PATH $CODEYARD_REMOTE_BIN $rest
        end
    end
    function __cy_preexec --on-event fish_preexec
        printf '\e]133;C\a'
    end
    function __cy_postexec --on-event fish_postexec
        printf '\e]133;D;%s\a' $status
    end
    function __cy_prompt --on-event fish_prompt
        printf '\e]7;file://%s%s\a' (hostname) (string replace -a '%' '%25' -- "$PWD")
        printf '\e]133;A\a'
        __cy_wrap_prompt
    end
    # 133;B marks where typing starts: printed after the user's fish_prompt. config.fish (and a theme such as starship or
    # tide) defines fish_prompt after this file runs, and may define it again later, so it is wrapped just before each
    # prompt is drawn, once per definition.
    function __cy_wrap_prompt
        functions -q fish_prompt; or return
        string match -q '*__cy_user_prompt*' -- (functions fish_prompt); and return
        functions -e __cy_user_prompt
        functions -c fish_prompt __cy_user_prompt
        function fish_prompt
            __cy_user_prompt
            printf '\e]133;B\a'
        end
    end
end
