       IDENTIFICATION DIVISION.
       PROGRAM-ID. OCURRED.
      * REDEFINES on OCCURS tables: element k of the redefining table
      * overlays element k of the target, synced per element.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 T-N     PIC 9(3) OCCURS 3 TIMES.
       01 T-X     PIC X(3) REDEFINES T-N OCCURS 3 TIMES.
       01 U-A     PIC 9(4) OCCURS 2 TIMES.
       01 U-B     PIC 9(4) REDEFINES U-A OCCURS 2 TIMES.
       PROCEDURE DIVISION.
           MOVE 123 TO T-N(1)
           MOVE 456 TO T-N(2)
           MOVE 789 TO T-N(3)
           DISPLAY T-X(1)
           DISPLAY T-X(2)
           DISPLAY T-X(3)
           MOVE "A1B" TO T-X(2)
           DISPLAY T-N(2)
           DISPLAY T-X(1)
           DISPLAY T-X(2)
           MOVE 11 TO U-A(1)
           MOVE 22 TO U-A(2)
           DISPLAY U-B(1)
           DISPLAY U-B(2)
           MOVE 33 TO U-B(2)
           DISPLAY U-A(2)
           STOP RUN.
