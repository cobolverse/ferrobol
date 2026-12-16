       IDENTIFICATION DIVISION.
       PROGRAM-ID. EXITSECT.
      * PROCEDURE DIVISION sections are not implemented, so EXIT SECTION
      * must be a compile error rather than a silent no-op.
       PROCEDURE DIVISION.
       MAIN-PARA.
           EXIT SECTION
           STOP RUN.
