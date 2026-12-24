[Routine "{{ name }}", {{ due }}: {% if manual %}started by hand{% else %}it runs {{ when }}{% if ends is not none %}, until {{ ends }}{% endif %}{% endif %}. Nobody is watching this run, so don't wait for answers: do the work, then end with a short report for the bot's chat: what you found, and whether anything needs the person.]

{{ instructions }}
