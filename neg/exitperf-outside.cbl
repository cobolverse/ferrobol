       IDENTIFICATION DIVISION.
       PROGRAM-ID. EXITPERF.
      * EXIT PERFORM is only valid inside an inline PERFORM.
       PROCEDURE DIVISION.
       MAIN-PARA.
           DISPLAY "BEFORE"
           EXIT PERFORM
           STOP RUN.
